---
name: lyric-video
description: Build 9:16 lyric/karaoke videos in rustren schema 1.2 from an .lrc file plus a track. Converts plain or enhanced LRC into word-level timing, bakes a measured RMS envelope into keyframes for a real audio pulse, and emits one-card-per-line lyric scenes with wrapped rows. Enforces word-synced (not estimated) timing and per-line legibility.
---

# Lyric Video (`rustren` Schema 1.2)

Karaoke-style lyric scenes: one card per lyric line, the whole line visible across one or
two centred rows (a balanced third row is a last resort for very long lines), the sung
word lit in accent colour, and a background that reacts to the **measured** audio envelope.

## 1. Trigger & Scope

Use for:
- Lyric videos, karaoke tracks, sing-along clips, subtitle-driven music edits.
- Any scene whose text timing comes from an `.lrc` rather than ASR.

Do **not** use for:
- Talking-head clips with speech-only audio (`caption-clips` — the word-pop engine is shared).
- Beat-cut montages with no lyrics (`beat-sync` pattern: `rustren beats` + cuts).

> **Rights gate**: lyrics and recordings are two separate copyrights. Only process your
> own songs, licensed recordings, or public-domain material. Do not produce upload-ready
> lyric videos from third-party commercial tracks. Internal pipeline tests should use a
> synthetic track (see §6).

## 2. Pipeline (4 commands)

```bash
S=skills
# 0. NO .lrc? tap one (5 min for a 4 min song). Tapping beats guessing.
python3 $S/lyric-video/scripts/tap_lrc.py lyrics.txt song.wav --out song.lrc --mode word
#    no audio player on this machine? play the song elsewhere and use --manual
#    no TTY/automation? --times 1.0,1.4,1.9,...

# 1. LYRICS — .lrc -> words.json (word-level when the file is enhanced)
python3 $S/lyric-video/scripts/lrc_import.py song.lrc --audio track.wav --out work/words.json

# 2. ENVELOPE — real RMS per frame -> keyframes for the pulse
python3 $S/lyric-video/scripts/envelope.py track.wav --fps 15 --out work/env.json

# 3. SCENE — one card per line, 1-2 rows (3 as last resort), gradient backdrop + audio pulse
python3 $S/caption-clips/scripts/build.py work/words.json --style lyric \
  --audio track.wav --loudnorm work/mix.wav \
  --bg-gradient "#120B1F,#2A1240" --pulse work/env.json \
  --font $S/caption-clips/assets/fonts/Inter-Black.ttf --family "Inter Black" \
  --credit "Music: \"Song\" by Artist — CC BY 4.0" \
  --out work/lyric.scene.json --snapshot 5.0,13.0

# 4. SHIP
rustren validate work/lyric.scene.json
rustren render work/lyric.scene.json -o work/preview.mp4 --draft
rustren qa work/preview.mp4
rustren render work/lyric.scene.json -o work/final.mp4 --crf 18
```

`build.py` lives in `caption-clips` on purpose: the word-pop engine, font measurement and
loudnorm are identical, only the layout preset differs (`--style lyric`).

## 3. LRC Authoring (the part that decides quality)

Written timing beats every visual choice. Prefer **enhanced LRC**:

```lrc
[ti:Song]
[ar:You]
[offset:0]
[00:12.50]<00:12.50>first <00:12.85>word <00:13.20>timed <00:13.70>here
```

| Form | Word timing | Use |
|---|---|---|
| `[mm:ss.xx] line` | none, spread by characters | fallback only |
| `[mm:ss.xx] <mm:ss.xx>word ...` | exact per word | default |
| `[00:10.00][00:55.00] chorus` | per line, repeated | repeated choruses |
| `[offset:-500]` | shifts every stamp by ms | fix a constant drift |

Rules:
- One **line** per card. Never split a line into 1-3 word cards — that is the `clip` style.
- Keep lines singable in one breath; if a line wraps past two rows, rewrite it.
- Put a tag on **every** word for karaoke. A line with only some tags is flagged
  `partial_tags` and the gaps are interpolated between the nearest stamps, so the output
  is monotonic but not truly word-synced.
- Plain LRC is rejected unless `--spread` is passed, and each affected line is flagged
  `estimated_timing`. Do not ship estimated timing as if it were synced.

## 4. Quality Floor

1. **One line = one card**, shown as 1 row, or 2 balanced rows when the font would drop
   below the safe reading size. A balanced 3-row split is a last resort for very long
   lines. Rows split at word boundaries only.
2. **Font**: measured via one `rustren layout` pass; max 112 px, floor 52 px. Shrink to fit
   before wrapping.
3. **Active word**: accent colour + 1.06 scale + full opacity; idle words stay at 0.72 so
   the eye tracks the beat. Never highlight two words at once.
4. **Contrast**: dark outline `#000000CC` at 6 % of font size on every word. A gradient
   backdrop is not a substitute for the outline.
5. **Pulse**: driven by `envelope.py` (measured RMS), not by the `waveform` layer — that
   layer is procedural and only looks like audio.
6. **Loudness**: −14 LUFS, true peak ≤ −1.5 dBTP for the final mix.
7. **Headroom**: leave 1 s of tail after the last word; do not cut on the final syllable.
8. **Attribution**: CC BY (and most free licences) require credit. Use `--credit` so the
   line is burned into the last `--credit-sec` seconds *and* paste it in the description.

## 5. Known Pitfalls

| Symptom | Cause | Fix |
|---|---|---|
| Words drift late inside a line | plain LRC spread | author enhanced tags, or re-time by hand |
| Whole video drifts by a constant | missing `[offset:]` | add the offset in ms, negative = earlier |
| Second chorus out of sync | repeated stamp missing | duplicate the stamp `[00:10.00][00:55.00]` |
| Background pulses but does not match hits | envelope fps too low or `--gain` wrong | `--fps 20`, then `--gain` to taste |
| Layer looks like it "reacts" but is static | you used `waveform` (procedural sin/cos) | use `--pulse env.json` |
| Line spills past the safe area | 3+ rows | rewrite the line, or raise `--bg-gradient` contrast and shrink |
| `layout` shows nested rows overlapping | row container width not set | keep `width: avail` on the inner row containers |
| Tapping feels consistently late | key latency / reaction time | `--offset -0.15` while tapping, or `-` to nudge 50 ms |
| `tap_lrc` says "no audio player found" | Termux ships `ffmpeg` without `ffplay` | play the song in another app and pass `--manual`, or install `mpv`/`termux-api` |
| Credit text rejected by schema | `text` layers have no `width` | `build.py` already uses `max_width` + `text_align: center` |

## 6. Synthetic Test Recipe (no third-party audio)

```bash
ffmpeg -f lavfi -i "aevalsrc=exprs='0.9*sin(2*PI*55*t)*exp(-16*mod(t,0.5))':s=48000:d=24" \
  -ac 1 -ar 48000 track.wav
rustren beats track.wav          # 120 BPM -> beats every 0.5 s
```

Author a throwaway `.lrc` with placeholder words, run the pipeline, render a draft
(24 s renders in ~3 s at 480p), then discard both files.

## 7. Optional: Beat-Aware Sections

For intro/verse/chorus colour changes, reuse the beat grid:

```bash
rustren beats track.wav > work/beats.json
```

Cut section changes on a downbeat (every 4th beat), not on every beat, and change the
backdrop gradient or pulse colour per section. Keep one scene per section and concatenate
with ffmpeg when the look must change hard.

## 8. Tests

```bash
python3 -m unittest discover -s skills/lyric-video/tests -v
```

Covers enhanced vs plain LRC, offset/multi-stamp handling, spread flagging, RMS
normalisation, row balancing, one-card-per-line grouping, and tap-session stamping
(undo, shift, interpolation, line mode).
