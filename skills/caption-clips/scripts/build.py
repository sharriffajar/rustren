#!/usr/bin/env python3
"""build.py — words.json -> rustren scene (9:16).

Two styles:

  clip   (default) talking-head repurpose, 1-3 word cards, word pop
  lyric  one card per lyric line, bigger type, centred, optional gradient backdrop
         and a real-audio pulse driven by ``envelope.py``

Pipeline:
  1. drop ASR noise tags ([Musik], ...)
  2. group words into cards
  3. measure every word with `rustren layout` at font_size 100, then pick the
     largest font that keeps the card inside the safe margins
  4. emit a scene
  5. optional: ffmpeg loudnorm to -14 LUFS for the mix

Usage:
  python build.py words.json --video source_720p.mp4 --audio source.wav \
      --out clip.scene.json --loudnorm mix.wav --snapshot 12.4,80.1
  python build.py words.json --style lyric --audio track.wav --bg-gradient "#0B1020,#1B2A4A" \
      --pulse env.json --out lyric.scene.json
"""

from __future__ import annotations

import argparse
import json
import os
import re
import subprocess
import sys
import tempfile

NOISE_TAG = re.compile(r"^[\[(](musik|music|applause|tepuk tangan|tertawa|laughter|"
                       r"suara|sound|noise|inaudible|tidak jelas)[\])]$", re.I)

W, H = 1080, 1920
SIDE_MARGIN = 80
MAX_WORDS = 3
PAUSE_BREAK = 0.55      # seconds of silence that forces a new card
MIN_CARD = 0.34         # seconds; shorter cards get merged into the previous one
BASE_FONT = 96
MIN_FONT = 44

STYLES = {
    "clip": {"card_top": 1310, "card_h": 230, "base_font": BASE_FONT, "min_font": MIN_FONT,
             "max_words": MAX_WORDS, "pause_break": PAUSE_BREAK, "min_card": MIN_CARD,
             "max_em": 9.4, "scrim": True, "outline": 0.055, "idle_opacity": 0.62,
             "pop_scale": 1.14},
    "lyric": {"card_top": 740, "card_h": 520, "base_font": 112, "min_font": 52,
              "max_words": 999, "pause_break": 999.0, "min_card": 0.20, "max_em": 60.0,
              "scrim": False, "outline": 0.060, "idle_opacity": 0.72, "pop_scale": 1.06},
}


def log(m: str) -> None:
    print(m, flush=True)


def rustren_bin(explicit: str | None) -> str:
    if explicit:
        return explicit
    from shutil import which
    p = which("rustren")
    if not p:
        sys.exit("error: rustren not on PATH (pass --rustren)")
    return p


# --------------------------------------------------------------------------- #
# cards
# --------------------------------------------------------------------------- #

def card_estimate(texts: list[str]) -> float:
    """Rough width in em for a bold face; refined by real measurement."""
    return sum(0.60 * len(t) for t in texts) + 0.20 * (len(texts) - 1)


def group_cards(lines: list[dict], words: list[dict], keep_noise: bool,
                max_words: int = MAX_WORDS, pause_break: float = PAUSE_BREAK,
                min_card: float = MIN_CARD, max_em: float = 9.4) -> tuple[list[dict], int]:
    cards: list[dict] = []
    skipped = 0
    for ln in lines:
        bucket: list[dict] = []
        for wi in ln["words"]:
            w = words[wi]
            txt = w["text"].strip()
            if not txt:
                continue
            if not keep_noise and NOISE_TAG.match(txt):
                skipped += 1
                continue
            if bucket and (w["t0"] - bucket[-1]["t1"] > pause_break
                           or len(bucket) >= max_words
                           or card_estimate([b["text"] for b in bucket] + [txt]) > max_em):
                cards.append(_mk_card(bucket))
                bucket = []
            bucket.append(w)
        if bucket:
            cards.append(_mk_card(bucket))

    merged: list[dict] = []
    for c in cards:
        same_line = merged and \
            merged[-1]["words"][-1].get("line") == c["words"][0].get("line")
        if merged and same_line and c["t1"] - c["t0"] < min_card \
                and len(merged[-1]["words"]) + len(c["words"]) <= max_words \
                and c["t0"] - merged[-1]["t1"] < 0.30:
            merged[-1]["words"].extend(c["words"])
            merged[-1]["t1"] = c["t1"]
        else:
            merged.append(c)

    for c in merged:
        c["t0"] = max(0.0, round(c["words"][0]["t0"] - 0.05, 3))
        c["t1"] = round(c["words"][-1]["t1"] + 0.10, 3)
    for i, c in enumerate(merged):
        c["t1"] = max(c["t1"], round(c["t0"] + 0.05, 3))
        if i + 1 < len(merged):
            next_t0 = merged[i + 1]["t0"]
            if c["t1"] > next_t0 - 0.02:
                target = next_t0 - 0.02
                if target >= c["t0"] + 0.05:
                    c["t1"] = round(target, 3)
                elif next_t0 > c["t0"]:
                    c["t1"] = round(next_t0, 3)
    return merged, skipped


def _mk_card(words: list[dict]) -> dict:
    return {"words": list(words), "t0": words[0]["t0"], "t1": words[-1]["t1"]}


# --------------------------------------------------------------------------- #
# measurement
# --------------------------------------------------------------------------- #

def measure(rustren: str, texts: list[str], font: str, family: str, weight: int,
            workdir: str) -> dict[str, float]:
    """Return {text: width_at_100px}. One layout pass for all unique words."""
    probe = {
        "schema_version": "1.2",
        "canvas": {"width": W, "height": H, "fps": 30, "duration_secs": 1, "background": "#000000"},
        "fonts": [font] if font else [],
        "layers": [
            {"type": "text", "name": f"t{i}", "content": t, "x": 0, "y": 0,
             "font_size": 100, "font_weight": weight,
             **({"font_family": family} if family else {})}
            for i, t in enumerate(texts)
        ],
    }
    path = os.path.join(workdir, "probe.json")
    with open(path, "w", encoding="utf-8") as fh:
        json.dump(probe, fh, ensure_ascii=False)
    proc = subprocess.run([rustren, "layout", path, "--t", "0"],
                          capture_output=True, text=True)
    if proc.returncode != 0:
        sys.exit(f"error: layout probe failed\n{proc.stderr.strip()[-600:]}")
    out = {}
    for node in json.loads(proc.stdout):
        name = node.get("name") or ""
        if not name.startswith("t"):
            continue
        tm = node.get("text_measured") or {}
        out[texts[int(name[1:])]] = float(tm.get("width") or node.get("w") or 1.0)
    return out


def fit_font(card: dict, ratios: dict[str, float], base_font: int = BASE_FONT,
             min_font: int = MIN_FONT) -> int:
    avail = W - 2 * SIDE_MARGIN
    gap = 18 * (len(card["words"]) - 1)
    em = sum(ratios.get(w["text"].strip(), 1.0) for w in card["words"]) / 100.0
    if em <= 0:
        return base_font
    return max(min_font, min(base_font, int((avail - gap) / em)))


def layout_rows(card: dict, ratios: dict[str, float], base_font: int,
                min_font: int, avail: float) -> tuple[list[list[dict]], int]:
    """Fit a card into 1..3 centred rows, returning (rows, font_size)."""
    def width_em(ws: list[dict]) -> float:
        return sum(ratios.get(w["text"].strip(), 1.0) for w in ws) / 100.0

    def font_for(ws: list[dict]) -> int:
        gap = 18 * (len(ws) - 1)
        em = max(1e-6, width_em(ws))
        return int((avail - gap) / em)

    words = card["words"]
    one = min(base_font, font_for(words))
    if one >= min_font or len(words) < 2:
        return [words], max(min_font, one)

    best: tuple[int, list[list[dict]]] | None = None
    for k in range(1, len(words)):
        a, b = words[:k], words[k:]
        fs = min(base_font, font_for(a), font_for(b))
        if best is None or fs > best[0]:
            best = (fs, [a, b])
    if best and best[0] >= min_font:
        return best[1], best[0]

    if len(words) >= 3:
        base_len, extra = divmod(len(words), 3)
        sizes = [base_len + (1 if i < extra else 0) for i in range(3)]
        rows, at = [], 0
        for size in sizes:
            rows.append(words[at:at + size])
            at += size
        fs = min([base_font] + [font_for(r) for r in rows if r])
        return rows, max(min_font, fs)
    return [words], min_font


# --------------------------------------------------------------------------- #
# scene emission
# --------------------------------------------------------------------------- #

def word_layer(w: dict, card: dict, fs: int, family: str, accent: str, idx: int,
               max_w: int | None = None, outline: float = 0.055,
               idle_opacity: float = 0.62, pop_scale: float = 1.14) -> dict:
    t0, t1 = w["t0"], w["t1"]
    return {
        "type": "text",
        "name": f"w{idx}",
        "content": w["text"].strip(),
        "font_size": fs,
        "font_weight": 900,
        **({"font_family": family} if family else {}),
        "color": "#FFFFFF",
        "max_width": max_w or int(fs * 4),
        "outline": {"color": "#000000CC", "width": max(2, round(fs * outline))},
        "opacity": idle_opacity,
        "animations": [
            {"property": "color", "keyframes": [
                {"time": round(max(0.0, t0 - 0.02), 3), "value": "#FFFFFF"},
                {"time": round(t0, 3), "value": accent, "easing": "ease_out_quad"},
                {"time": round(t1, 3), "value": "#FFFFFF", "easing": "ease_out_quad"},
            ]},
            {"property": "scale", "keyframes": [
                {"time": round(t0, 3), "value": 1.0},
                {"time": round(t0 + 0.07, 3), "value": pop_scale, "easing": "ease_out_back"},
                {"time": round(t1 + 0.05, 3), "value": 1.0, "easing": "ease_in_out_quad"},
            ]},
            {"property": "opacity", "keyframes": [
                {"time": round(t0, 3), "value": idle_opacity},
                {"time": round(t0 + 0.05, 3), "value": 1.0, "easing": "ease_out_quad"},
                {"time": round(t1, 3), "value": idle_opacity, "easing": "ease_in_quad"},
            ]},
        ],
    }


def pulse_layer(env_path: str, card_top: int, card_h: int, color: str) -> dict | None:
    with open(env_path, encoding="utf-8") as fh:
        doc = json.load(fh)
    if isinstance(doc, list):  # envelope.py --keyframes output
        log("warning: --pulse needs envelope.py JSON (frames/t/v), got a keyframe array; "
            "ignoring (drop --keyframes when writing the pulse file)")
        return None
    frames = doc.get("frames") if isinstance(doc, dict) else None
    if not frames:
        return None
    pts = []
    for f in frames:
        if not isinstance(f, dict) or "t" not in f or "v" not in f:
            log("warning: --pulse frame without t/v; ignoring pulse")
            return None
        try:
            t, v = float(f["t"]), float(f["v"])
        except (TypeError, ValueError):
            log("warning: --pulse frame has non-numeric t/v; ignoring pulse")
            return None
        pts.append((t, min(1.0, max(0.0, v))))
    scale_kf = [{"time": round(t, 3), "value": round(0.90 + 0.18 * v, 4),
                 "easing": "linear"} for t, v in pts]
    op_kf = [{"time": round(t, 3), "value": round(0.10 + 0.26 * v, 4),
              "easing": "linear"} for t, v in pts]
    return {
        "type": "rect", "name": "pulse",
        "x": 40, "y": card_top - 80, "width": W - 80, "height": card_h + 160,
        "color": color, "blur": 120, "opacity": 0.16,
        "animations": [{"property": "scale", "keyframes": scale_kf},
                       {"property": "opacity", "keyframes": op_kf}],
    }


def emit_scene(cards: list[dict], ratios: dict[str, float], *,
               video: str | None, audio: str | None, font: str | None, family: str,
               accent: str, duration: float, style: str = "clip",
               blur: float = 30.0, focus_x: float = 0.5, layout: str = "pad",
               bg_gradient: str | None = None, pulse: dict | None = None,
               credit: str | None = None, credit_sec: float = 4.0,
               credit_color: str = "#FFFFFFCC") -> dict:
    st = STYLES[style]
    layers: list[dict] = []

    if bg_gradient:
        stops = [c.strip() for c in bg_gradient.split(",") if c.strip()]
        if len(stops) != 2:
            raise ValueError("bg_gradient needs '#A,#B'")
        first, last = stops
        layers.append({
            "type": "container", "name": "bg", "position": "absolute",
            "x": 0, "y": 0, "width": W, "height": H,
            "gradient": {"type": "linear", "angle": 90,
                         "stops": [{"offset": 0.0, "color": first},
                                   {"offset": 1.0, "color": last}]},
        })

    if video:
        if layout == "fill":
            layers.append({"type": "video", "name": "source", "src": video,
                           "x": 0, "y": 0, "width": W, "height": H, "fit": "cover",
                           "focal_x": focus_x, "end_sec": round(duration, 2), "muted": True})
        else:
            layers.append({"type": "video", "name": "bg", "src": video,
                           "x": 0, "y": 0, "width": W, "height": H, "fit": "cover",
                           "focal_x": focus_x, "blur": blur, "opacity": 0.9,
                           "end_sec": round(duration, 2), "muted": True})
            layers.append({"type": "rect", "name": "dim", "x": 0, "y": 0,
                           "width": W, "height": H, "color": "#08080F8C"})
            fg_h = round(W * 9 / 16 / 2) * 2
            layers.append({"type": "video", "name": "fg", "src": video,
                           "x": 0, "y": (H - fg_h) // 2 - 120, "width": W, "height": fg_h,
                           "fit": "contain", "end_sec": round(duration, 2), "muted": True})

    if st["scrim"]:
        layers.append({
            "type": "container", "name": "scrim", "position": "absolute",
            "x": 0, "y": 1040, "width": W, "height": 880,
            "gradient": {"type": "linear", "angle": 90,
                         "stops": [{"offset": 0.0, "color": "#00000000"},
                                   {"offset": 1.0, "color": "#000000D9"}]},
        })
    if pulse:
        layers.append(pulse)

    avail = W - 2 * SIDE_MARGIN
    wi = 0
    for ci, card in enumerate(cards):
        rows, fs = layout_rows(card, ratios, st["base_font"], st["min_font"], avail) \
            if style == "lyric" else ([card["words"]],
                                      fit_font(card, ratios, st["base_font"], st["min_font"]))

        def make_word(w: dict) -> dict:
            max_w = int(ratios.get(w["text"].strip(), 1.0) * fs) + 10
            layer = word_layer(w, card, fs, family, accent, wi, max_w,
                               outline=st["outline"], idle_opacity=st["idle_opacity"],
                               pop_scale=st["pop_scale"])
            return layer

        if len(rows) == 1:
            children = []
            for w in rows[0]:
                children.append(make_word(w))
                wi += 1
        else:
            children = []
            for row in rows:
                row_children = []
                for w in row:
                    row_children.append(make_word(w))
                    wi += 1
                children.append({"type": "container", "name": f"row{ci}_{len(children)}",
                                 "width": avail, "layout": {"direction": "row",
                                                            "justify_content": "center",
                                                            "align_items": "center", "gap": 18},
                                 "children": row_children})
        layers.append({
            "type": "container", "name": f"card{ci}", "position": "absolute",
            "x": 0, "y": st["card_top"], "width": W, "height": st["card_h"],
            "start_sec": card["t0"],
            "end_sec": round(max(card["t1"], card["t0"] + 0.05), 3),
            "layout": {"direction": "column" if len(rows) > 1 else "row",
                       "justify_content": "center", "align_items": "center",
                       "gap": 12 if len(rows) > 1 else 18},
            "children": children,
        })

    if credit:
        layers.append({
            "type": "text", "name": "credit",
            "content": credit, "x": SIDE_MARGIN,
            "y": min(H - 80, st["card_top"] + st["card_h"] + 30),
            "max_width": W - 2 * SIDE_MARGIN, "font_size": 28, "font_weight": 500,
            "font_family": family or None,
            "color": credit_color, "text_align": "center", "opacity": 0.9,
            "start_sec": round(max(0.0, duration - credit_sec), 2),
            "end_sec": round(duration, 2),
        })

    scene = {
        "schema_version": "1.2",
        "canvas": {"width": W, "height": H, "fps": 30,
                   "duration_secs": round(duration, 2), "background": "#000000"},
        "fonts": [font] if font else [],
        "layers": layers,
    }
    if audio:
        scene["audio"] = [{"src": audio, "volume": 1.0,
                           "trim_end_sec": round(duration, 2)}]
    return scene


# --------------------------------------------------------------------------- #
# audio / qa helpers
# --------------------------------------------------------------------------- #

def loudnorm(src: str, dst: str) -> None:
    from shutil import which
    ff = which("ffmpeg") or sys.exit("error: ffmpeg not found")
    proc = subprocess.run([ff, "-y", "-i", src,
                           "-af", "loudnorm=I=-14:TP=-1.5:LRA=11",
                           "-ar", "48000", "-ac", "1", dst],
                          capture_output=True, text=True)
    if proc.returncode != 0:
        sys.exit(f"error: loudnorm failed\n{proc.stderr.strip()[-600:]}")


def snapshot(rustren: str, scene: str, times: list[float], outdir: str) -> list[str]:
    os.makedirs(outdir, exist_ok=True)
    outs = []
    for t in times:
        dst = os.path.join(outdir, f"frame_{t:.2f}.png")
        proc = subprocess.run([rustren, "snapshot", scene, "-t", f"{t}", "-o", dst],
                              capture_output=True, text=True)
        if proc.returncode != 0:
            log(f"warning: snapshot at {t}s failed: {proc.stderr.strip()[-300:]}")
        else:
            outs.append(dst)
    return outs


# --------------------------------------------------------------------------- #

def main() -> None:
    ap = argparse.ArgumentParser(description="words.json -> rustren caption/lyric scene")
    ap.add_argument("words", help="words.json (ingest.py or lrc_import.py)")
    ap.add_argument("--out", default="clip.scene.json", help="scene JSON to write")
    ap.add_argument("--style", choices=tuple(STYLES), default="clip")
    ap.add_argument("--video", help="cover-cropped background video")
    ap.add_argument("--audio", help="audio track for the scene")
    ap.add_argument("--loudnorm", metavar="WAV", help="write a -14 LUFS mix here and use it")
    ap.add_argument("--font", help="font file (.ttf/.otf) registered in the scene")
    ap.add_argument("--family", default="", help="font family name inside that file")
    ap.add_argument("--accent", default="#FFD84D", help="active-word colour (default #FFD84D)")
    ap.add_argument("--bg-gradient", metavar="#A,#B", help="full-canvas linear gradient")
    ap.add_argument("--pulse", metavar="ENV", help="envelope.json from envelope.py (real-audio pulse)")
    ap.add_argument("--pulse-color", default="#FF4D6D", help="pulse rect colour")
    ap.add_argument("--credit", help="licence credit line shown at the end (CC BY requires one)")
    ap.add_argument("--credit-sec", type=float, default=4.0, help="credit on-screen seconds (default 4)")
    ap.add_argument("--credit-color", default="#FFFFFFCC", help="credit text colour")
    ap.add_argument("--max-duration", type=float,
                    help="only keep cards starting before this many seconds (draft renders)")
    ap.add_argument("--layout", choices=("pad", "fill"), default="pad",
                    help="pad = blurred plate + full frame (default); fill = cover crop")
    ap.add_argument("--blur", type=float, default=30.0, help="pad-mode background blur (default 30)")
    ap.add_argument("--focus-x", type=float, default=0.5, help="horizontal focus 0..1 (default 0.5)")
    ap.add_argument("--keep-noise", action="store_true", help="keep [Musik]-style ASR tags")
    ap.add_argument("--snapshot", help="comma-separated timestamps for QA PNGs")
    ap.add_argument("--rustren", help="path to rustren binary")
    args = ap.parse_args()

    if args.bg_gradient:
        stops = [c for c in args.bg_gradient.split(",") if c.strip()]
        if len(stops) != 2:
            sys.exit("error: --bg-gradient needs exactly two colours, e.g. '#0B1020,#1B2A4A'")

    rustren = rustren_bin(args.rustren)
    with open(args.words, encoding="utf-8") as fh:
        doc = json.load(fh)
    words, lines = doc["words"], doc["lines"]
    dur = float(doc["meta"].get("duration_sec") or 0)
    if dur <= 0 and (args.audio or args.loudnorm):
        from shutil import which
        ff = which("ffprobe")
        if ff:
            p = subprocess.run([ff, "-v", "error", "-show_entries", "format=duration",
                                "-of", "csv=p=0", args.audio or args.loudnorm],
                               capture_output=True, text=True)
            try:
                dur = float(p.stdout.strip())
            except ValueError:
                dur = 0.0
    duration = (dur or 8.0) + 0.25

    st = STYLES[args.style]
    cards, skipped = group_cards(lines, words, args.keep_noise,
                                 max_words=st["max_words"],
                                 pause_break=st["pause_break"],
                                 min_card=st["min_card"], max_em=st["max_em"])
    if args.max_duration:
        cards = [c for c in cards if c["t0"] < args.max_duration]
        for c in cards:
            c["t1"] = min(c["t1"], args.max_duration)
        duration = min(duration, args.max_duration)
    if not cards:
        sys.exit("error: no caption cards produced from " + args.words)
    if not args.max_duration:
        duration = max(duration, cards[-1]["t1"] + 1.0)

    unique = sorted({w["text"].strip() for c in cards for w in c["words"]})
    with tempfile.TemporaryDirectory(prefix="cap_build_") as work:
        ratios = measure(rustren, unique, args.font, args.family, 900, work) if unique else {}

    audio = args.audio
    if args.loudnorm:
        loudnorm(args.audio or sys.exit("error: --loudnorm needs --audio"), args.loudnorm)
        audio = args.loudnorm

    pulse = None
    if args.pulse:
        pulse = pulse_layer(args.pulse, st["card_top"], st["card_h"], args.pulse_color)
        if pulse is None:
            log("warning: --pulse file had no frames, ignoring")

    scene = emit_scene(cards, ratios, video=args.video, audio=audio,
                       font=args.font, family=args.family, accent=args.accent,
                       duration=duration, style=args.style, blur=args.blur,
                       focus_x=args.focus_x, layout=args.layout,
                       bg_gradient=args.bg_gradient, pulse=pulse,
                       credit=args.credit, credit_sec=args.credit_sec,
                       credit_color=args.credit_color)

    out = os.path.abspath(args.out)
    base = os.path.dirname(out)

    def rel(p: str | None) -> str | None:
        return os.path.relpath(os.path.abspath(p), base) if p else None

    for layer in scene["layers"]:
        if layer["type"] == "video":
            layer["src"] = rel(args.video)
    if "audio" in scene:
        scene["audio"][0]["src"] = rel(audio)
    scene["fonts"] = [rel(f) for f in scene["fonts"]]

    with open(out, "w", encoding="utf-8") as fh:
        json.dump(scene, fh, ensure_ascii=False, indent=1)

    avail_w = W - 2 * SIDE_MARGIN
    fonts_used = sorted({layout_rows(c, ratios, st["base_font"], st["min_font"], avail_w)[1]
                         if args.style == "lyric"
                         else fit_font(c, ratios, st["base_font"], st["min_font"])
                         for c in cards})
    sums = sum(len(c["words"]) for c in cards)
    log(f"style={args.style} cards={len(cards)} words={sums} noise_skipped={skipped} fonts={fonts_used}")
    log(f"scene -> {out}")

    if args.snapshot:
        times = [float(x) for x in args.snapshot.split(",") if x.strip()]
        outs = snapshot(rustren, out, times, os.path.join(base, "snapshots"))
        log(f"snapshots: {len(outs)} -> {os.path.join(base, 'snapshots')}")
    log("next: rustren validate " + os.path.basename(out))


if __name__ == "__main__":
    main()
