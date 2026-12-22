---
name: lyric-video
description: Create high-craft kinetic lyric videos (1:1 or 9:16) in rustren using a 33-technique motion-design playbook distilled across 10 real viral edits—composable reveal grammar, typography hierarchy, anchor-chain 3D lockups, polarity flips, white-to-red punch flashes, letter-scatter exits, 3D echo cards with gloss sheen, and stereo-safe 44.1 kHz audio.
---

# Lyric Video Craft Playbook (`rustren` Schema 1.2)

One reference video carries **multiple** reusable techniques—never reduce a video to a single label. The playbook below catalogs **33 transferable techniques** extracted by dense frame-by-frame study (3 fps transition strips + cut cadence) of 10 real lyric edits (`720×720`, `720×540`, `702×396`, `1280×720`, `736×414`, 25–30 fps, stereo 44.1 kHz AAC).

## 1. Reusable Technique Catalog (Mix & Compose Freely)

### A. Entrance & Reveal Grammar
1. **Ghost-preview illumination** (`#03`): render the whole phrase at its final coordinates at `opacity: 0.14`, then sweep active words to `1.0` left-to-right so text never jumps horizontally.
2. **Fixed-slot progressive reveal** (`#02`, `#10`): spawn each word strictly at its final justified/centered position (`opacity: 0 → 1`)—never re-center the row as new words arrive.
3. **Mixed solid + hollow outline inside one phrase** (`#03`): alternate filled glyphs and hollow stroked glyphs (`color: "#00000000"` + `outline: "#FFFFFF"`) word-by-word—or even syllable-by-syllable (`SE` hollow / `CRE` solid / `TS` hollow).
4. **Typewriter char-by-char with soft blur settle** (`#03`, `#09`): stagger characters (`text_animator` mode `"char"` or stepped substrings) fading from `blur: 10 → 0`.
5. **Focus-pull line handoff** (`#08`): outgoing line slides upward while blurring (`blur: 0 → 8, opacity: 1 → 0.25`); incoming line slides upward while sharpening (`blur: 6 → 0, opacity: 0.42 → 1.0`).
6. **Aperture / shape-mask reveal** (`#01`): reveal a word inside a stylized shape opening (eye/ring/window) via Clipen `vector2d` `clip()` mask or layered framing.
7. **Portal zoom-through glyph** (`#05`): nest the incoming phrase inside the hollow counter of a giant letter (`"O"`), then scale through into the next shot.

### B. Typography & Hierarchy Grammar
8. **Two-tier extreme scale contrast** (`#09`): stack a tiny uppercase lead-in (`32–44px`) tightly above a giant hero word (`116–180px`).
9. **Justified full-width variable line sizing** (`#10`): scale each row inversely to its character count so short words (`ON`, `THE`) become monumental while long words (`SEASONS`, `MORNING`) stay crisp at identical visual width.
10. **Vertical word-per-line tower** (`#06`): stack short lines strictly 1 word per row, center-aligned, pulsing softly.
11. **Giant background serif + glowing foreground lead** (`#06`): anchor a huge serif word (`220–360px`, dark `#0D0000` on crimson or `#FFFFFF` on black) behind a compact white glowing lead phrase (`48–78px`).
12. **Stretched vertical climax** (`#05`): apply `scale_y: 1.35..1.50` on a single climactic word (`TONIGHT`) for dramatic poster tension.
13. **Micro-slanted pairing** (`#09`): rotate stacked lead+hero together (`-3°..+4°`) inside a `container` (`text` rejects `rotation` directly).
14. **Dual-case & dual-weight pairing** (`#05`): mix small italic lowercase lead words with giant uppercase bold or double-outlined impact words on the same beat.

### C. Transitions & Continuity
15. **Anchor-chain pivot** (`#07`): keep the *outgoing* phrase alive, shrink and rotate it `-90°` to become the left vertical spine of the *incoming* hero word—continuity beats hard cuts.
16. **Parallax Z-recede handoff** (`#01`): push the outgoing lyric upward while blurring (`blur: 0 → 10, opacity: 1 → 0.45`) as the next headline enters sharp underneath with a diagonal sheen.
17. **White → Accent → White punch flash** (`#09`): climax word enters dim gray, lights pure white, flashes crimson (`#FF202A`) on the peak transient, then settles white.
18. **Letter-scatter explosion exit** (`#09`): split the exiting climax word into individual character layers drifting outward with rotation and `opacity → 0` as the next word drops into center.
19. **Live `difference` polarity bar wipe** (`#03`): sweep a white `rect` with `blend_mode: "difference"` (`scale_x: 0 → 1`) across high-contrast B/W type, inverting glyphs live inside the band.
20. **Tilted full-bleed ribbon squeeze** (`#03`): tilt a white ribbon strip (`-2°..+2°`) while animating `scale_y` from tall block down to a tight horizontal strip carrying the final line.
21. **Polarized swap of identical lockup** (`#06`): cut the exact same depth composition from *(crimson bg / black giant serif / glowing white fg)* to *(black bg / glowing white giant serif / translucent red fg)*.
22. **Contrast + scale smash cut** (`#03`): hard-cut from a dense dark shot directly onto blinding `#FFFFFF` holding one tiny black word (`"Are"`).

### D. Spatial, Camera & Atmospheric Depth
23. **3D-tilted card over blurred echo of itself** (`#05`): float a crisp tilted card (`rotate_x`, `rotate_y`, `perspective: 900`) over a giant blurred duplicate (`blur: 20, opacity: 0.35`) of the same layout for instant depth.
24. **Diagonal glossy specular sheen sweep** (`#01`, `#05`): animate a soft angled translucent white stripe sliding across card faces or metallic display glyphs.
25. **3D multi-plane typography room/cube** (`#07`): position lyric phrases on orthogonal planes tilted via `rotate_x` / `rotate_y` / `perspective` and tumble the camera between faces.
26. **Blurred foreground silhouette parallax** (`#01`): drift 2–3 soft dark silhouettes (`blur: 6..12`) across foreground depth layers on clean color fields.
27. **True text bloom glow** (`#06`, `#09`): duplicate the `text` layer right behind itself with `blur: 16..24, blend_mode: "screen", opacity: 0.80..0.88`—never a giant rectangular box.
28. **Directional `motion_blur` whips & `echo` trails** (`#05`, `#07`): turn on `motion_blur` during fast `x`/`y`/`rotate_y` whips and `echo` for kinetic trailing ghosts (`ICE`).
29. **CRT scanlines + film grain + dark vignette bezel** (`#10`, `#02`, `#06`): single combined-`<path>` SVG scanline overlay (`opacity: 0.14..0.22`) + `grain_mode: "film"` + `vignette: 0.35..0.62`.
30. **Micro-jitter & film dust anchor motif** (`#02`): pin one tiny centered emblem (`★` or dot) whose color flips cleanly with binary `#0A0A0A` ↔ `#F2F2EF` polarity shots.

### E. Narrative & UI Metaphors (Use Without Copying Brands)
31. **3D-tilted chat/message lyric card** (`#01`): type phrases live inside an input bar, pop into stacked rounded bubbles, add a `"..."` typing pause before a reply beat—using original unbranded styling.
32. **Unbranded spinning vinyl/emblem outro** (`#05`): slow continuous `rotation` disc closing the track over a dark moody plate.
33. **Silhouette + speed-line interlude** (`#01`): drop a tiny silhouette *inside* a giant display letter, then cut to an angled speed-line fall to punctuate a lyric metaphor (`"falling"`).

## 2. Preset Styles in `scripts/build_lyric.py`

| `--style` | Combines Techniques | Best Section / Tempo |
|---|---|---|
| `frost` | #5 focus-pull handoff, #2 fixed-slot sweep, #29 subtle film grain | Emotional verse, slow/mid (0 hard cuts/min) |
| `neon` | #3 hollow+solid alternation, #8 two-tier contrast, #13 micro-slant, #17 white→red→white punch flash, #18 letter-scatter exit, #27 true bloom | Pop / dark pre-chorus (4–12 cuts/min) |
| `wall` | #15 anchor-chain `-90°` pivot, #25 3D tilted plane, #28 `motion_blur` whip | Rap / drop / rhythmic hook (10–35 cuts/min) |
| `bw_invert` | #1 ghost-preview, #2 fixed-slot reveal, #19 `difference` bar wipe, #20 tilted bar, #29 film grain + vignette, #30 flipping `★` anchor | Alt-indie / rock hook (20–55 cuts/min) |
| `crimson_depth` | #11 giant serif + glowing lead, #21 polarized swap (red/black ↔ black/white), #27 bloom, #29 grain | Dramatic chorus climax (10–20 cuts/min) |
| `card_echo` | #23 3D tilted card over blurred echo, #24 diagonal gloss sheen sweep, #2 progressive text | Verse / bridge storytelling (0–8 cuts/min) |
| `crt_poster` | #2 fixed-slot reveal, #9 justified variable line sizing, #29 single-path scanlines + heavy vignette | Lo-fi / nostalgic outro (12–20 cuts/min) |

Use `"sections": [...]` in a JSON spec to sequence multiple presets across a song just like real edits do.

## 3. Verified `rustren 0.8.2` Rules & Gotchas

- **Hollow stroked text**: `color: "#00000000"` + `outline: {"color": "#FFFFFF", "width": 4..5}` works natively.
- **Rotation**: `text` rejects `rotation` directly—wrap inside a `container` with `rotation`.
- **Flex wrap**: `layout.flex_wrap` is a **boolean** (`true`), not `"wrap"`.
- **Hard cuts**: intervals are inclusive (`start_sec <= t <= end_sec`), so use `end_sec = next_start - 0.001` to stay overlap-free and blank-free under `--draft` (`12 fps`).
- **Audio**: preserve **stereo `44100 Hz`** (never pass `-ac 1` to `ffmpeg loudnorm`). Clamp `duration_secs` and `trim_end_sec` to actual media duration.
- **Fonts**: always bundle open-licensed fonts into `assets/fonts/` and set `font_family` explicitly on every text layer.

## 4. What to Reject (Anti-Patterns)

- Watermarks, platform end-cards, streaming-app brand logos, copyrighted lyrics/footage/photos.
- Blurred rectangular glow boxes behind captions.
- Generic yellow-karaoke-only defaults over dark purple gradients.
- Illegible mid-transition warps that stay smeared during readable beats.

## 5. Usage

```bash
# Multi-archetype original demo (all 7 presets, stereo-safe 44.1 kHz)
python3 skills/lyric-video/scripts/build_lyric.py skills/lyric-video/examples/demo_original.json \
  --out-dir out/lyric-demo

# Single style from enhanced or plain .lrc
python3 skills/lyric-video/scripts/build_lyric.py track.lrc \
  --style wall --title "Title" --artist "Artist" --audio stereo.wav --loudnorm out/mix.wav \
  --size 1080x1080 --out-dir out/my-lyric

# Validate & draft preview
RUSTREN_BIN=/root/rustren/target/debug/rustren
$RUSTREN_BIN gate out/lyric-demo/scene.json --allow-warnings --save-snapshots out/lyric-demo/snapshots --error-format json
$RUSTREN_BIN render out/lyric-demo/scene.json -o out/lyric-demo/preview_draft.mp4 --draft
```
