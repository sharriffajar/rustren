---
name: caption-clips
description: Turn a talking-head source (YouTube URL, podcast, interview, webinar) into 9:16 vertical clips with word-level karaoke captions using rustren schema 1.2. Ships a zero-dependency ingest (yt-dlp + json3 per-word timing), a measured-font caption scene builder, and an ASR cleanup/QA gate. Enforces 3-word cards, safe-zone captions, legibility contrast, and loudness normalisation.
---

# Caption Clips (`rustren` Schema 1.2)

Repurpose long horizontal recordings into vertical, subtitle-driven clips: blurred plate + full-frame foreground, three-word cards, and a per-word pop on the syllable being spoken.

## 1. Trigger & Scope

Use this skill for:
- Podcast / interview / webinar / talking-head clips for Reels, TikTok, Shorts.
- Repurposing a horizontal recording into 9:16 without destroying framing.
- Any scene whose caption timing must follow speech word-by-word.

Do **not** use for:
- Designed motion graphics (`simple-motion`), data stories (`editorial-data`), or fiction rigs (`dark-story`, `stick-figure`).
- Music videos with no speech (use `rustren beats` instead).

## 2. Pipeline (4 commands)

```bash
# 1. INGEST — URL or local file -> source.wav + source_720p.mp4 + words.json + manifest.json
python3 skills/caption-clips/scripts/ingest.py "https://youtu.be/XXXXXXXX" --out work/myclip --lang id,en

# 2. REVIEW — fix the flagged lines in work/myclip/words.json (see §5), then re-run build only

# 3. BUILD — measured-font caption scene (+ optional -14 LUFS mix and QA frames)
python3 skills/caption-clips/scripts/build.py work/myclip/words.json \
  --video work/myclip/source_720p.mp4 --audio work/myclip/source.wav \
  --loudnorm work/myclip/mix.wav \
  --font skills/caption-clips/assets/fonts/Inter-Black.ttf --family "Inter Black" \
  --out work/myclip/clip.scene.json --snapshot 12.4,80.1

# 4. SHIP — validate, draft preview, then final
rustren validate work/myclip/clip.scene.json
rustren render work/myclip/clip.scene.json -o work/myclip/preview.mp4 --draft
rustren qa work/myclip/preview.mp4
rustren render work/myclip/clip.scene.json -o work/myclip/final.mp4 --crf 18
```

`ingest.py` prints only statistics — never the transcript — so the ASR text stays local to the editor.

Useful flags:

| Script | Flag | Meaning |
|---|---|---|
| ingest | `--lang id,en` | manual subs win over auto subs, in priority order |
| ingest | `--no-video` | audio + words only (fast, ~1/3 the download) |
| ingest | `--max-height 720` | video ceiling for the foreground plate |
| build | `--layout pad\|fill` | `pad` = blurred plate + full frame (default), `fill` = cover crop |
| build | `--accent "#FFD84D"` | active-word colour |
| build | `--max-duration 20` | truncate for a draft render |
| build | `--keep-noise` | keep `[Musik]`-style tags instead of dropping them |

## 3. Quality Floor (non-negotiable)

1. **Card size**: 1–3 words, never more. Cards break at line ends and at pauses > 0.55 s.
2. **Reading speed**: ≤ 17 characters per second per card. Cards under 0.34 s are merged into the neighbour — never ship a flash frame.
3. **Safe zone**: caption band stays inside the `SAFE_ZONE_9_16` band (15 %–78 % vertical). The `clip` style uses `card_top = 1310` on 1080×1920, keeping text bottom above 1498 px.
4. **Legibility**: every caption word carries a dark outline (`#000000CC`, width ≈ 5.5 % of font size) plus a bottom scrim. Never depend on the video being dark.
5. **One active word**: exactly one word is highlighted per instant. The active word gets accent colour + `scale 1.14` + full opacity; idle words sit at `0.62` opacity.
6. **Font**: measure, do not guess. `build.py` runs one `rustren layout` probe over all unique words at `font_size: 100` and picks the largest size that fits `1080 − 2×80` px. Range is clamped to 96 px (max) and 44 px (min).
7. **Loudness**: mix to **−14 LUFS**, true peak ≤ −1.5 dBTP (`--loudnorm`). Loudness is part of the delivery, not a post-thought.
8. **Rights**: only process material you own, have licensed, or that carries a permissive licence. Never strip watermarks or re-upload third-party work.

## 4. Layout Modes

| Mode | Layers | Use when |
|---|---|---|
| `pad` (default) | `bg` (cover + `blur`, opacity 0.9) → `dim` → `fg` (`contain`, full 1080 wide) | Source is 16:9 and framing matters (faces, charts, demos) |
| `fill` | single `cover` layer with `focal_x` | Source already vertical, or the centre crop is the point |

`fill` on a 16:9 source keeps only ~31 % of the width — verify with a snapshot before committing, and set `--focus-x` to the speaker.

## 5. ASR Cleanup Protocol

`words.json` carries `flags[]`. Review in this order:

| Flag | Action |
|---|---|
| `noise_tag` | Dropped by default; re-check the gap left behind |
| `long_line` / `dense_line` | Split or re-time the card; do not let 9+ words ride one caption |
| `low_conf` | Listen to that second and correct the text; auto-captions mishear names and numbers |
| `dup_lines` | Rolling-caption repeats removed automatically — verify none was real speech |
| `timing_overlap` | Word windows clamped automatically; spot-check fast speakers |
| `gap` | Silence > 2 s with no caption — fine, but avoid a card that holds across it |

Numbers, units, brand names, and acronyms are the highest-risk tokens: fix them by hand before rendering.

## 6. Known Pitfalls

| Symptom | Cause | Fix |
|---|---|---|
| `HTTP Error 403` on media download | YouTube now needs a JS runtime | `pkg install deno` (yt-dlp-ejs is a dependency of the Termux package) |
| `Cross-device link` error | `$TMPDIR` is ext4, output on `/sdcard` FUSE | Already handled by `place()` — do not use `os.replace` for final moves |
| Coverage > 100 % | Rolling auto-caption events overlap | Handled by `dedupe()` + `deoverlap()`; if it persists, the source uses a different caption style |
| Thumbnail-sized video | `fill` on 16:9 | Switch to `--layout pad` |
| Captions drift late | `trim_start_sec` on the video but not the audio | Keep both layers untrimmed; cut the source with ffmpeg first |
| Lint: `AUDIO_MISSING_TRIM_END` | Audio longer than canvas | `build.py` sets `trim_end_sec` automatically — do not remove it |

## 7. QA Gate (before delivery)

1. `rustren validate` → 0 warnings.
2. `--snapshot` at first card, middle, and last card: text inside the safe band, no outline clipping, active word visible.
3. `rustren render --draft` → `rustren qa` reports PASS.
4. Watch the draft end-to-end: no card flashes, no card holds over a silent gap, no split word across cards.
5. Final render at 1080×1920 / 30 fps, CRF 18, `-14 LUFS` AAC 48 kHz.

## 8. Tests

```bash
python3 -m unittest discover -s skills/caption-clips/tests -v
```

Covers card grouping, 3-word cap, pause splitting, noise filtering, font floor, timing non-overlap, rolling-caption dedupe, and coverage double counting.
