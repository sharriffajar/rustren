#!/usr/bin/env python3
"""build.py — words.json -> rustren scene JSON (9:16 vertical, word-pop captions).

Pipeline:
  1. drop ASR noise tags ([Musik], [Tepuk tangan], ...)
  2. group words into caption cards (<= 3 words, never across a long pause)
  3. measure every word with `rustren layout` at font_size 100, then pick the
     largest font that keeps the card inside the safe margins
  4. emit a scene: cover-cropped video + bottom scrim + one container per card,
     each word animated (colour + scale + opacity) while it is being spoken
  5. optional: two-pass-free ffmpeg loudnorm to -14 LUFS for the mix

Usage:
  python build.py words.json --video source_720p.mp4 --audio source.wav \
      --out clip.scene.json --loudnorm mix.wav --snapshot 12.4,80.1
"""

from __future__ import annotations

import argparse
import json
import math
import os
import re
import subprocess
import sys
import tempfile

NOISE_TAG = re.compile(r"^[\[(](musik|music|applause|tepuk tangan|tertawa|laughter|"
                       r"suara|sound|noise|inaudible|tidak jelas)[\])]$", re.I)

W, H = 1080, 1920
SIDE_MARGIN = 80
CARD_TOP = 1310
CARD_H = 230
MAX_WORDS = 3
PAUSE_BREAK = 0.55      # seconds of silence that forces a new card
MIN_CARD = 0.34         # seconds; shorter cards get merged into the previous one
BASE_FONT = 96
MIN_FONT = 44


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
    """Rough width in em for a bold condensed-ish face; refined by real measurement."""
    return sum(0.60 * len(t) for t in texts) + 0.20 * (len(texts) - 1)


def group_cards(lines: list[dict], words: list[dict], keep_noise: bool) -> tuple[list[dict], int]:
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
            if bucket and (w["t0"] - bucket[-1]["t1"] > PAUSE_BREAK
                           or len(bucket) >= MAX_WORDS
                           or card_estimate([b["text"] for b in bucket] + [txt]) > 9.4):
                cards.append(_mk_card(bucket))
                bucket = []
            bucket.append(w)
        if bucket:
            cards.append(_mk_card(bucket))

    # merge cards that are too brief to read
    merged: list[dict] = []
    for c in cards:
        if merged and c["t1"] - c["t0"] < MIN_CARD and len(merged[-1]["words"]) + len(c["words"]) <= MAX_WORDS \
                and c["t0"] - merged[-1]["t1"] < 0.30:
            merged[-1]["words"].extend(c["words"])
            merged[-1]["t1"] = c["t1"]
        else:
            merged.append(c)

    # sequential timing clean-up: no overlaps, no zero-length cards
    for i, c in enumerate(merged):
        c["t0"] = max(0.0, round(c["words"][0]["t0"] - 0.05, 3))
        c["t1"] = round(c["words"][-1]["t1"] + 0.10, 3)
    for i, c in enumerate(merged):
        if i + 1 < len(merged) and c["t1"] > merged[i + 1]["t0"] - 0.02:
            c["t1"] = round(max(c["t0"] + 0.15, merged[i + 1]["t0"] - 0.02), 3)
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
    json.dump(probe, open(path, "w", encoding="utf-8"), ensure_ascii=False)
    proc = subprocess.run([rustren, "layout", path, "--t", "0"],
                          capture_output=True, text=True)
    if proc.returncode != 0:
        sys.exit(f"error: layout probe failed\n{proc.stderr.strip()[-600:]}")
    doc = json.loads(proc.stdout)
    out = {}
    for node in doc:
        name = node.get("name") or ""
        if not name.startswith("t"):
            continue
        tm = node.get("text_measured") or {}
        idx = int(name[1:])
        out[texts[idx]] = float(tm.get("width") or node.get("w") or 1.0)
    return out


def fit_font(card: dict, ratios: dict[str, float]) -> int:
    avail = W - 2 * SIDE_MARGIN
    gap = 18 * (len(card["words"]) - 1)
    em = sum(ratios.get(w["text"].strip(), 1.0) for w in card["words"]) / 100.0
    if em <= 0:
        return BASE_FONT
    return max(MIN_FONT, min(BASE_FONT, int((avail - gap) / em)))


# --------------------------------------------------------------------------- #
# scene emission
# --------------------------------------------------------------------------- #

def word_layer(w: dict, card: dict, fs: int, family: str, accent: str, idx: int,
               max_w: int | None = None) -> dict:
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
        "outline": {"color": "#000000CC", "width": max(2, round(fs * 0.055))},
        "opacity": 0.62,
        "animations": [
            {"property": "color", "keyframes": [
                {"time": round(max(0.0, t0 - 0.02), 3), "value": "#FFFFFF"},
                {"time": round(t0, 3), "value": accent, "easing": "ease_out_quad"},
                {"time": round(t1, 3), "value": "#FFFFFF", "easing": "ease_out_quad"},
            ]},
            {"property": "scale", "keyframes": [
                {"time": round(t0, 3), "value": 1.0},
                {"time": round(t0 + 0.07, 3), "value": 1.14, "easing": "ease_out_back"},
                {"time": round(t1 + 0.05, 3), "value": 1.0, "easing": "ease_in_out_quad"},
            ]},
            {"property": "opacity", "keyframes": [
                {"time": round(t0, 3), "value": 0.62},
                {"time": round(t0 + 0.05, 3), "value": 1.0, "easing": "ease_out_quad"},
                {"time": round(t1, 3), "value": 0.62, "easing": "ease_in_quad"},
            ]},
        ],
    }


def emit_scene(doc: dict, cards: list[dict], ratios: dict[str, float], *,
               video: str | None, audio: str | None, font: str | None, family: str,
               accent: str, duration: float, layout: str = "pad",
               blur: float = 30.0, focus_x: float = 0.5) -> dict:
    layers: list[dict] = []
    if video:
        if layout == "fill":
            layers.append({"type": "video", "name": "source", "src": video,
                           "x": 0, "y": 0, "width": W, "height": H, "fit": "cover",
                           "focal_x": focus_x, "end_sec": round(duration, 2), "muted": True})
        else:
            # classic repurpose look: blurred cover plate behind a fully visible plate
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
    layers.append({
        "type": "container", "name": "scrim", "position": "absolute",
        "x": 0, "y": 1040, "width": W, "height": 880,
        "gradient": {"type": "linear", "angle": 90,
                     "stops": [{"offset": 0.0, "color": "#00000000"},
                               {"offset": 1.0, "color": "#000000D9"}]},
    })

    wi = 0
    for ci, card in enumerate(cards):
        fs = fit_font(card, ratios)
        children = []
        for w in card["words"]:
            max_w = int(ratios.get(w["text"].strip(), 1.0) * fs) + 10
            children.append(word_layer(w, card, fs, family, accent, wi, max_w))
            wi += 1
        layers.append({
            "type": "container", "name": f"card{ci}", "position": "absolute",
            "x": 0, "y": CARD_TOP, "width": W, "height": CARD_H,
            "start_sec": card["t0"], "end_sec": card["t1"],
            "layout": {"direction": "row", "justify_content": "center",
                       "align_items": "center", "gap": 18},
            "children": children,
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
    ap = argparse.ArgumentParser(description="words.json -> rustren 9:16 word-pop caption scene")
    ap.add_argument("words", help="words.json produced by ingest.py")
    ap.add_argument("--out", default="clip.scene.json", help="scene JSON to write")
    ap.add_argument("--video", help="cover-cropped background video")
    ap.add_argument("--audio", help="audio track for the scene")
    ap.add_argument("--loudnorm", metavar="WAV", help="write a -14 LUFS mix here and use it")
    ap.add_argument("--font", help="font file (.ttf/.otf) registered in the scene")
    ap.add_argument("--family", default="", help="font family name inside that file")
    ap.add_argument("--accent", default="#FFD84D", help="active-word colour (default #FFD84D)")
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

    rustren = rustren_bin(args.rustren)
    doc = json.load(open(args.words, encoding="utf-8"))
    words, lines = doc["words"], doc["lines"]
    duration = doc["meta"]["duration_sec"] + 0.25

    cards, skipped = group_cards(lines, words, args.keep_noise)
    if args.max_duration:
        cards = [c for c in cards if c["t0"] < args.max_duration]
        for c in cards:
            c["t1"] = min(c["t1"], args.max_duration)
        duration = min(duration, args.max_duration)
    unique = sorted({w["text"].strip() for c in cards for w in c["words"]})

    with tempfile.TemporaryDirectory(prefix="cap_build_") as work:
        ratios = measure(rustren, unique, args.font, args.family, 900, work) if unique else {}

    audio = args.audio
    if args.loudnorm:
        loudnorm(args.audio or sys.exit("error: --loudnorm needs --audio"), args.loudnorm)
        audio = args.loudnorm

    scene = emit_scene(doc, cards, ratios, video=args.video, audio=audio,
                       font=args.font, family=args.family, accent=args.accent,
                       duration=duration, layout=args.layout, blur=args.blur,
                       focus_x=args.focus_x)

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

    json.dump(scene, open(out, "w", encoding="utf-8"), ensure_ascii=False, indent=1)

    fonts_used = sorted({fit_font(c, ratios) for c in cards}) if cards else []
    log(f"cards={len(cards)} words={sum(len(c['words']) for c in cards)} "
        f"noise_skipped={skipped} fonts={fonts_used}")
    log(f"scene -> {out}")

    if args.snapshot:
        times = [float(x) for x in args.snapshot.split(",") if x.strip()]
        outs = snapshot(rustren, out, times, os.path.join(base, "snapshots"))
        log(f"snapshots: {len(outs)} -> {os.path.join(base, 'snapshots')}")
    log("next: rustren validate " + os.path.basename(out))


if __name__ == "__main__":
    main()
