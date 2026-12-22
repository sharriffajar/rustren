#!/usr/bin/env python3
"""build_lyric.py — Multi-technique kinetic lyric video compiler for rustren (Schema 1.2).

Zero external dependencies (Python 3.9+ stdlib only).

Preset styles (each composes multiple techniques from SKILL.md):
  frost          Focus-pull blur handoff + fixed-slot word sweep + subtle film grain
  neon           Two-tier contrast + mixed hollow/solid words + white->red->white punch flash
                 + letter-scatter explosion exit + true text bloom
  wall           Anchor-chain -90 deg spine pivot + 3D tilted plane + motion_blur whip
  bw_invert      Ghost-preview illumination + binary polarity flip + tilted difference bar
                 + flipping star anchor + film grain
  crimson_depth  Giant serif anchor + glowing lead + polarized swap (red/black <-> black/white)
  card_echo      3D-tilted unbranded lyric card over blurred echo + diagonal gloss sheen sweep
  crt_poster     Justified variable line sizing + fixed-slot reveal + single-path scanlines
"""

from __future__ import annotations

import argparse
import json
import math
import os
import re
import shutil
import subprocess
import sys
from pathlib import Path
from typing import Any, Dict, List, Optional, Tuple

STYLES = ("frost", "neon", "wall", "bw_invert", "crimson_depth", "card_echo", "crt_poster")
FONT_FILES = (
    "LiberationSans-Bold.ttf",
    "LiberationSerif-Bold.ttf",
    "LiberationSerif-BoldItalic.ttf",
    "Allo-Black.otf",
)
SANS = "Liberation Sans"
SERIF = "Liberation Serif"
DISPLAY = "Allo"

LRC_STAMP = re.compile(r"\[(\d+):(\d+(?:\.\d+)?)\]")
WORD_STAMP = re.compile(r"<(\d+):(\d+(?:\.\d+)?)>([^<]+)")
LRC_META = re.compile(r"^\[([a-z]+):(.*)\]$", re.I)


def cut_end(t1: float, total_dur: float) -> float:
    return round(t1 - 0.001 if t1 < total_dur - 1e-4 else total_dur, 3)


def dedup_kfs(kfs: List[Dict[str, Any]]) -> List[Dict[str, Any]]:
    out: List[Dict[str, Any]] = []
    for kf in kfs:
        if out and kf["time"] <= out[-1]["time"]:
            out[-1] = kf
        else:
            out.append(kf)
    return out


def probe_duration(path: Optional[str]) -> float:
    if not path or not os.path.isfile(path):
        return 0.0
    ffprobe = shutil.which("ffprobe")
    if not ffprobe:
        return 0.0
    proc = subprocess.run(
        [ffprobe, "-v", "error", "-show_entries", "format=duration", "-of", "csv=p=0", path],
        capture_output=True, text=True,
    )
    try:
        return float(proc.stdout.strip()) if proc.returncode == 0 else 0.0
    except ValueError:
        return 0.0


def loudnorm_stereo(src: str, dst: str) -> None:
    """Normalize loudness to -14 LUFS while preserving stereo channels and 44.1 kHz."""
    ffmpeg = shutil.which("ffmpeg")
    if not ffmpeg:
        raise RuntimeError("ffmpeg not found in PATH")
    proc = subprocess.run(
        [ffmpeg, "-y", "-i", src, "-af", "loudnorm=I=-14:TP=-1.5:LRA=11", "-ar", "44100", dst],
        capture_output=True, text=True,
    )
    if proc.returncode != 0:
        raise RuntimeError(f"ffmpeg loudnorm failed:\n{proc.stderr[-600:]}")


def parse_ts(mm: str, ss: str) -> float:
    return int(mm) * 60.0 + float(ss)


def parse_lrc(text: str, default_line_dur: float = 2.6, audio_dur: float = 0.0) -> Dict[str, Any]:
    meta: Dict[str, str] = {}
    raw_lines: List[Tuple[float, str]] = []
    offset_sec = 0.0
    for line in text.splitlines():
        s = line.strip()
        if not s:
            continue
        m = LRC_META.match(s)
        if m:
            k, v = m.group(1).lower(), m.group(2).strip()
            if k == "ti":
                meta["title"] = v
            elif k == "ar":
                meta["artist"] = v
            elif k == "offset":
                try:
                    offset_sec = float(v) / 1000.0
                except ValueError:
                    pass
            continue
        stamps = list(LRC_STAMP.finditer(s))
        if not stamps:
            continue
        body = s[stamps[-1].end():].strip()
        if not body:
            continue
        for st in stamps:
            raw_lines.append((max(0.0, parse_ts(st.group(1), st.group(2)) + offset_sec), body))
    raw_lines.sort(key=lambda x: x[0])

    sections: List[Dict[str, Any]] = []
    for i, (t0, body) in enumerate(raw_lines):
        nxt = raw_lines[i + 1][0] if i + 1 < len(raw_lines) else (audio_dur or t0 + default_line_dur)
        t1 = max(t0 + 0.4, nxt)
        wt = list(WORD_STAMP.finditer(body))
        words: List[Dict[str, Any]] = []
        if wt:
            for j, wm in enumerate(wt):
                wt0 = max(t0, parse_ts(wm.group(1), wm.group(2)) + offset_sec)
                wt1 = (
                    max(wt0 + 0.08, parse_ts(wt[j + 1].group(1), wt[j + 1].group(2)) + offset_sec)
                    if j + 1 < len(wt)
                    else max(wt0 + 0.12, t1)
                )
                txt = wm.group(3).strip()
                if txt:
                    words.append({"text": txt, "t0": round(wt0, 3), "t1": round(wt1, 3)})
            plain = " ".join(w["text"] for w in words)
        else:
            tokens = [tok for tok in body.split() if tok]
            plain = " ".join(tokens)
            step = (t1 - t0) / max(1, len(tokens))
            for j, tok in enumerate(tokens):
                words.append({"text": tok, "t0": round(t0 + j * step, 3), "t1": round(t0 + (j + 1) * step, 3)})
        sections.append({"text": plain, "t0": round(t0, 3), "t1": round(t1, 3), "words": words})
    dur = audio_dur if audio_dur > 0 else (sections[-1]["t1"] if sections else 4.0)
    return {"title": meta.get("title", ""), "artist": meta.get("artist", ""), "duration_secs": round(dur, 3), "lines": sections}


def split_hero(text: str) -> Tuple[str, str]:
    toks = text.strip().split()
    if len(toks) <= 1:
        return "", (toks[0] if toks else "")
    if len(toks) == 2:
        return toks[0], toks[1]
    return " ".join(toks[:-1]), toks[-1]


def word_box_w(text: str, fs: float, cap_w: float, pad: float = 24.0, em: float = 0.78) -> float:
    return round(min(cap_w, max(fs * 0.8, len(text) * fs * em + pad)), 1)


def glow_text(
    name: str,
    content: str,
    x: float,
    y: float,
    size: float,
    color: str,
    t0: float,
    t1: float,
    *,
    family: str = SANS,
    weight: int = 700,
    anchor: str = "center",
    max_width: Optional[float] = None,
    text_align: str = "center",
    letter_spacing: float = 0.0,
    glow_color: Optional[str] = None,
    glow_blur: float = 20.0,
    glow_opacity: float = 0.85,
    outline: Optional[Dict[str, Any]] = None,
    extra_anims: Optional[List[Dict[str, Any]]] = None,
    glow_anims: Optional[List[Dict[str, Any]]] = None,
) -> List[Dict[str, Any]]:
    base: Dict[str, Any] = {
        "type": "text", "position": "absolute", "content": content,
        "x": round(x, 1), "y": round(y, 1), "anchor": anchor,
        "font_family": family, "font_size": round(size, 1), "font_weight": weight,
        "text_align": text_align, "letter_spacing": round(letter_spacing, 1),
        "start_sec": round(t0, 3), "end_sec": round(t1, 3),
    }
    if max_width is not None:
        base["max_width"] = round(max_width, 1)
    out: List[Dict[str, Any]] = []
    if glow_color:
        gl = dict(base)
        gl["name"] = f"{name}_glow"
        gl["color"] = glow_color
        gl["blur"] = glow_blur
        gl["blend_mode"] = "screen"
        gl["opacity"] = glow_opacity
        anims = list(glow_anims if glow_anims is not None else (extra_anims or []))
        if anims:
            gl["animations"] = anims
        out.append(gl)
    fg = dict(base)
    fg["name"] = name
    fg["color"] = color
    if outline:
        fg["outline"] = outline
    if extra_anims:
        fg["animations"] = extra_anims
    out.append(fg)
    return out


# --------------------------------------------------------------------------- #
# 1. frost — Focus-pull blur handoff + fixed-slot word sweep (#08)
# --------------------------------------------------------------------------- #

def build_frost_layers(lines: List[Dict[str, Any]], w: int, h: int, meta: Dict[str, Any], s0: float, s1: float, total: float) -> List[Dict[str, Any]]:
    u = min(w, h) / 1080.0
    pad_x = round(92 * u)
    avail_w = w - pad_x * 2
    cover_sz = round(92 * u)
    layers: List[Dict[str, Any]] = [
        {
            "type": "rect", "name": "frost_bg", "position": "absolute",
            "x": 0, "y": 0, "width": w, "height": h, "color": "#261A0C",
            "gradient": {
                "type": "radial", "cx": 0.28, "cy": 0.24, "r": 0.92,
                "stops": [
                    {"offset": 0.0, "color": "#9B6D2E"},
                    {"offset": 0.48, "color": "#4E3618"},
                    {"offset": 1.0, "color": "#1E1409"},
                ],
            },
            "grain": 0.03, "grain_mode": "film",
            "start_sec": s0, "end_sec": cut_end(s1, total),
        },
        {
            "type": "rect", "name": "frost_handle", "position": "absolute",
            "x": round(w * 0.5 - 56 * u), "y": round(46 * u),
            "width": round(112 * u), "height": round(8 * u), "radius": round(4 * u),
            "color": "#FFFFFF55",
            "start_sec": s0, "end_sec": cut_end(s1, total),
        },
        {
            "type": "rect", "name": "frost_art", "position": "absolute",
            "x": pad_x, "y": round(102 * u), "width": cover_sz, "height": cover_sz,
            "radius": round(14 * u), "color": "#D49B47",
            "gradient": {
                "type": "radial", "cx": 0.5, "cy": 0.55, "r": 0.65,
                "stops": [
                    {"offset": 0.0, "color": "#FFF2C2"},
                    {"offset": 0.45, "color": "#D48B28"},
                    {"offset": 1.0, "color": "#261808"},
                ],
            },
            "start_sec": s0, "end_sec": cut_end(s1, total),
        },
        {
            "type": "text", "name": "frost_title", "position": "absolute",
            "content": meta.get("title") or "Untitled Track",
            "x": pad_x + cover_sz + round(24 * u), "y": round(116 * u),
            "max_width": round(avail_w - cover_sz - 40 * u),
            "font_family": SANS, "font_size": round(34 * u), "font_weight": 700,
            "color": "#FFFFFF", "start_sec": s0, "end_sec": cut_end(s1, total),
        },
        {
            "type": "text", "name": "frost_artist", "position": "absolute",
            "content": meta.get("artist") or "Original",
            "x": pad_x + cover_sz + round(24 * u), "y": round(158 * u),
            "max_width": round(avail_w - cover_sz - 40 * u),
            "font_family": SANS, "font_size": round(26 * u), "font_weight": 700,
            "color": "#FFFFFF99", "start_sec": s0, "end_sec": cut_end(s1, total),
        },
    ]

    prev_y, active_y, next_y = round(h * 0.28), round(h * 0.44), round(h * 0.66)
    fs_act = round(70 * u)
    for idx, ln in enumerate(lines):
        lt0 = max(s0, float(ln["t0"]))
        lt1 = min(s1, float(ln["t1"]))
        if lt1 <= lt0:
            continue
        lc_end = cut_end(lt1, total)
        exit_t0 = round(max(lt0, lt1 - 0.26), 3)
        if idx > 0:
            layers.append({
                "type": "text", "name": f"frost_prev_{idx}", "position": "absolute",
                "content": lines[idx - 1]["text"], "x": pad_x, "y": prev_y, "max_width": avail_w,
                "font_family": SANS, "font_size": round(52 * u), "font_weight": 700,
                "color": "#FFFFFF", "opacity": 0.30, "blur": 6.0, "line_height": 1.12,
                "start_sec": lt0, "end_sec": lc_end,
                "animations": [
                    {"property": "y", "from": active_y - round(36 * u), "to": prev_y,
                     "start_sec": lt0, "end_sec": min(lt1, lt0 + 0.34), "easing": "ease_out_quad"},
                    {"property": "opacity", "from": 0.55, "to": 0.28,
                     "start_sec": lt0, "end_sec": min(lt1, lt0 + 0.30), "easing": "ease_out_quad"},
                ],
            })
        words = ln.get("words") or [{"text": tok, "t0": lt0, "t1": lt1} for tok in ln["text"].split()]
        word_children = []
        for wi, wd in enumerate(words):
            wt0, wt1 = max(lt0, float(wd["t0"])), min(lt1, float(wd["t1"]))
            word_children.append({
                "type": "text", "name": f"fw_{idx}_{wi}", "content": wd["text"],
                "font_family": SANS, "font_size": fs_act, "font_weight": 700,
                "color": "#FFFFFF", "max_width": word_box_w(wd["text"], fs_act, avail_w, 24 * u, 0.72),
                "opacity": 0.36,
                "animations": [{
                    "property": "opacity",
                    "keyframes": dedup_kfs([
                        {"time": round(lt0, 3), "value": 0.36},
                        {"time": round(max(lt0, wt0 - 0.02), 3), "value": 0.36},
                        {"time": round(min(wt1, wt0 + 0.06), 3), "value": 1.0, "easing": "ease_out_quad"},
                    ]),
                }],
            })
        # Active line rises sharp into focus and smoothly drifts up + dims on exit
        layers.append({
            "type": "container", "name": f"frost_active_{idx}", "position": "absolute",
            "x": pad_x, "y": active_y, "width": avail_w, "height": round(180 * u),
            "cascade_opacity": True,
            "layout": {"direction": "row", "flex_wrap": True, "justify_content": "start",
                       "align_items": "center", "column_gap": round(16 * u), "row_gap": round(8 * u)},
            "start_sec": lt0, "end_sec": lc_end,
            "animations": [
                {"property": "y", "keyframes": dedup_kfs([
                    {"time": round(lt0, 3), "value": active_y + round(38 * u)},
                    {"time": round(min(exit_t0, lt0 + 0.30), 3), "value": active_y, "easing": "ease_out_quad"},
                    {"time": round(lt1, 3), "value": active_y - round(24 * u), "easing": "ease_in_quad"},
                ])},
                {"property": "opacity", "keyframes": dedup_kfs([
                    {"time": round(lt0, 3), "value": 0.65},
                    {"time": round(min(exit_t0, lt0 + 0.18), 3), "value": 1.0, "easing": "ease_out_quad"},
                    {"time": exit_t0, "value": 1.0},
                    {"time": round(lt1, 3), "value": 0.45, "easing": "ease_in_quad"},
                ])},
            ],
            "children": word_children,
        })
        if idx + 1 < len(lines):
            layers.append({
                "type": "text", "name": f"frost_next_{idx}", "position": "absolute",
                "content": lines[idx + 1]["text"], "x": pad_x, "y": next_y, "max_width": avail_w,
                "font_family": SANS, "font_size": round(56 * u), "font_weight": 700,
                "color": "#FFFFFF", "opacity": 0.42, "blur": 4.5, "line_height": 1.14,
                "start_sec": lt0, "end_sec": lc_end,
                "animations": [{"property": "y", "from": next_y + round(24 * u), "to": next_y,
                                "start_sec": lt0, "end_sec": min(lt1, lt0 + 0.32), "easing": "ease_out_quad"}],
            })
    return layers


# --------------------------------------------------------------------------- #
# 2. neon — Mixed solid/outline + white->red->white punch flash + scatter exit (#03, #09)
# --------------------------------------------------------------------------- #

def build_neon_layers(lines: List[Dict[str, Any]], w: int, h: int, s0: float, s1: float, total: float) -> List[Dict[str, Any]]:
    u = min(w, h) / 1080.0
    layers: List[Dict[str, Any]] = [
        {"type": "rect", "name": "neon_bg", "position": "absolute",
         "x": 0, "y": 0, "width": w, "height": h, "color": "#000000",
         "start_sec": s0, "end_sec": cut_end(s1, total)}
    ]
    for idx, ln in enumerate(lines):
        lt0 = max(s0, float(ln["t0"]))
        lt1 = min(s1, float(ln["t1"]))
        if lt1 <= lt0:
            continue
        lc_end = cut_end(lt1, total)
        lead, hero = split_hero(ln["text"])
        mode = idx % 3  # 0: white->red->white punch flash, 1: hollow white outline, 2: scatter exit
        tilt = (-3.5, 3.0, -2.5)[idx % 3]
        hero_fs = round(min(176 * u, max(92 * u, (w * 0.78) / max(1, len(hero) * 0.62))))
        inner: List[Dict[str, Any]] = []

        if lead:
            # Mixed solid/outline lead tokens (inspired by #03 "SECRETS" alternation)
            lead_toks = lead.upper().split()
            lead_fs = round(42 * u)
            row_children = []
            for li, ltok in enumerate(lead_toks):
                hollow_lead = (li % 2 == 1 and len(lead_toks) > 1)
                row_children.append({
                    "type": "text", "name": f"neon_ld_{idx}_{li}", "content": ltok,
                    "font_family": DISPLAY, "font_size": lead_fs, "font_weight": 900,
                    "max_width": word_box_w(ltok, lead_fs, w * 0.86, 20 * u, 0.78),
                    "color": "#00000000" if hollow_lead else ("#FF242E" if mode == 0 else "#FFFFFF"),
                    **({"outline": {"color": "#FFFFFF", "width": max(2, round(2.5 * u))}} if hollow_lead else {}),
                })
            inner.append({
                "type": "container", "name": f"neon_lead_row_{idx}", "position": "absolute",
                "x": round(w * 0.08), "y": round(h * 0.5 - hero_fs * 0.96),
                "width": round(w * 0.84), "height": round(lead_fs * 1.45),
                "cascade_opacity": True,
                "layout": {"direction": "row", "justify_content": "center", "align_items": "center",
                           "column_gap": round(16 * u)},
                "animations": [{"property": "opacity", "from": 0.0, "to": 1.0,
                                "start_sec": lt0, "end_sec": min(lt1, lt0 + 0.12), "easing": "ease_out_quad"}],
                "children": row_children,
            })

        if mode == 0:
            # Technique #17: White -> Crimson -> White punch flash on peak beat
            dur = lt1 - lt0
            p1 = round(lt0 + dur * 0.34, 3)
            p2 = round(lt0 + dur * 0.62, 3)
            color_kfs = dedup_kfs([
                {"time": round(lt0, 3), "value": "#888888"},
                {"time": round(min(p1, lt0 + 0.14), 3), "value": "#FFFFFF", "easing": "ease_out_quad"},
                {"time": p1, "value": "#FF242E", "easing": "ease_out_expo"},
                {"time": p2, "value": "#FF242E", "easing": "linear"},
                {"time": round(min(lt1, p2 + 0.16), 3), "value": "#FFFFFF", "easing": "ease_out_quad"},
            ])
            inner.extend(glow_text(
                f"neon_hero_{idx}", hero.upper(), w * 0.5, h * 0.5 + round(14 * u),
                hero_fs, "#FFFFFF", lt0, lc_end,
                family=DISPLAY, weight=900, max_width=w * 0.90, letter_spacing=2 * u,
                glow_color="#FF1E26", glow_blur=26, glow_opacity=0.88,
                extra_anims=[
                    {"property": "color", "keyframes": color_kfs},
                    {"property": "scale", "from": 1.18, "to": 1.0, "start_sec": lt0,
                     "end_sec": min(lt1, lt0 + 0.16), "easing": "ease_out_expo"},
                ],
                glow_anims=[
                    {"property": "opacity", "keyframes": dedup_kfs([
                        {"time": round(lt0, 3), "value": 0.15},
                        {"time": p1, "value": 0.95, "easing": "ease_out_expo"},
                        {"time": p2, "value": 0.90, "easing": "linear"},
                        {"time": round(lt1, 3), "value": 0.35, "easing": "ease_in_quad"},
                    ])},
                ],
            ))
        elif mode == 1:
            # Technique #3: Crisp hollow stroked word
            inner.extend(glow_text(
                f"neon_hero_{idx}", hero.upper(), w * 0.5, h * 0.5 + round(14 * u),
                hero_fs, "#00000000", lt0, lc_end,
                family=DISPLAY, weight=900, max_width=w * 0.90, letter_spacing=2 * u,
                outline={"color": "#FFFFFF", "width": max(3, round(5 * u))},
                extra_anims=[
                    {"property": "scale", "from": 1.16, "to": 1.0, "start_sec": lt0,
                     "end_sec": min(lt1, lt0 + 0.16), "easing": "ease_out_expo"},
                    {"property": "opacity", "from": 0.0, "to": 1.0, "start_sec": lt0,
                     "end_sec": min(lt1, lt0 + 0.08), "easing": "ease_out_quad"},
                ],
            ))
        else:
            # Technique #18: Individual letter-scatter explosion exit (#09)
            chars = list(hero.upper())
            step_x = min(hero_fs * 0.68, (w * 0.78) / max(1, len(chars)))
            start_x = w * 0.5 - (len(chars) - 1) * step_x * 0.5
            burst_t0 = round(max(lt0 + 0.15, lt1 - 0.44), 3)
            for ci, ch in enumerate(chars):
                cx = start_x + ci * step_x
                cy = h * 0.5 + round(14 * u)
                ang = (ci - (len(chars) - 1) * 0.5) * 0.55 - 0.4
                dx = math.cos(ang - math.pi * 0.5) * (240 + (ci % 3) * 90) * u
                dy = math.sin(ang - math.pi * 0.5) * (180 + (ci % 2) * 110) * u
                rot = (-1 if ci % 2 == 0 else 1) * (32 + ci * 14)
                inner.append({
                    "type": "container", "name": f"neon_sc_{idx}_{ci}", "position": "absolute",
                    "x": round(cx - hero_fs * 0.5), "y": round(cy - hero_fs * 0.6),
                    "width": round(hero_fs), "height": round(hero_fs * 1.2),
                    "cascade_opacity": True,
                    "animations": [
                        {"property": "x", "from": round(cx - hero_fs * 0.5), "to": round(cx - hero_fs * 0.5 + dx),
                         "start_sec": burst_t0, "end_sec": lt1, "easing": "ease_in_quad"},
                        {"property": "y", "from": round(cy - hero_fs * 0.6), "to": round(cy - hero_fs * 0.6 + dy),
                         "start_sec": burst_t0, "end_sec": lt1, "easing": "ease_in_quad"},
                        {"property": "rotation", "from": 0.0, "to": rot,
                         "start_sec": burst_t0, "end_sec": lt1, "easing": "ease_in_quad"},
                        {"property": "opacity", "keyframes": dedup_kfs([
                            {"time": round(lt0, 3), "value": 0.0},
                            {"time": round(min(burst_t0, lt0 + 0.08), 3), "value": 1.0, "easing": "ease_out_quad"},
                            {"time": burst_t0, "value": 1.0},
                            {"time": round(lt1, 3), "value": 0.0, "easing": "ease_in_quad"},
                        ])},
                    ],
                    "children": glow_text(
                        f"neon_ch_{idx}_{ci}", ch, hero_fs * 0.5, hero_fs * 0.6,
                        hero_fs, "#FFFFFF", lt0, lc_end,
                        family=DISPLAY, weight=900, max_width=hero_fs,
                        glow_color="#FFFFFF", glow_blur=20, glow_opacity=0.78,
                    ),
                })

        layers.append({
            "type": "container", "name": f"neon_grp_{idx}", "position": "absolute",
            "x": 0, "y": 0, "width": w, "height": h, "rotation": tilt,
            "start_sec": lt0, "end_sec": lc_end,
            "children": inner,
        })
    return layers


# --------------------------------------------------------------------------- #
# 3. bw_invert — Ghost preview + fixed-slot + tilted difference bar + star (#02, #03)
# --------------------------------------------------------------------------- #

def build_bw_invert_layers(lines: List[Dict[str, Any]], w: int, h: int, s0: float, s1: float, total: float) -> List[Dict[str, Any]]:
    u = min(w, h) / 1080.0
    layers: List[Dict[str, Any]] = []
    for idx, ln in enumerate(lines):
        lt0 = max(s0, float(ln["t0"]))
        lt1 = min(s1, float(ln["t1"]))
        if lt1 <= lt0:
            continue
        lc_end = cut_end(lt1, total)
        dark = (idx % 2 == 0)
        bg = "#0A0A0A" if dark else "#F2F2EF"
        ink = "#F4F4F0" if dark else "#0B0B0B"
        layers.append({
            "type": "rect", "name": f"bw_bg_{idx}", "position": "absolute",
            "x": 0, "y": 0, "width": w, "height": h, "color": bg,
            "vignette": 0.44, "grain": 0.06, "grain_mode": "film",
            "start_sec": lt0, "end_sec": lc_end,
        })
        words = ln.get("words") or [{"text": tok, "t0": lt0, "t1": lt1} for tok in ln["text"].split()]
        word_children = []
        fs = round(min(96 * u, max(64 * u, 92 * u - max(0, len(words) - 4) * 6 * u)))
        # Technique #1: Ghost-preview illumination — upcoming words stay dimly seated (0.14) at final slot
        for wi, wd in enumerate(words):
            wt0, wt1 = max(lt0, float(wd["t0"])), min(lt1, float(wd["t1"]))
            word_children.append({
                "type": "text", "name": f"bw_w_{idx}_{wi}", "content": wd["text"],
                "font_family": SERIF, "font_size": fs, "font_weight": 700, "color": ink,
                "max_width": word_box_w(wd["text"], fs, w - round(192 * u), 24 * u, 0.78),
                "opacity": 0.14,
                "animations": [{
                    "property": "opacity",
                    "keyframes": dedup_kfs([
                        {"time": round(lt0, 3), "value": 0.14},
                        {"time": round(max(lt0, wt0 - 0.01), 3), "value": 0.14},
                        {"time": round(wt0, 3), "value": 0.45},
                        {"time": round(min(wt1, wt0 + 0.08), 3), "value": 1.0, "easing": "ease_out_quad"},
                    ]),
                }],
            })
        layers.append({
            "type": "container", "name": f"bw_card_{idx}", "position": "absolute",
            "x": round(96 * u), "y": round(h * 0.34), "width": w - round(192 * u), "height": round(h * 0.32),
            "layout": {"direction": "row", "flex_wrap": True, "justify_content": "center",
                       "align_items": "center", "column_gap": round(22 * u), "row_gap": round(10 * u)},
            "start_sec": lt0, "end_sec": lc_end,
            "children": word_children,
        })
        # Techniques #19 & #20: Tilted difference-blend ribbon bar squeezing height slightly on reveal
        if idx % 2 == 0:
            bar_t0 = round(min(lt1 - 0.08, lt0 + (lt1 - lt0) * 0.42), 3)
            layers.append({
                "type": "rect", "name": f"bw_inv_bar_{idx}", "position": "absolute",
                "x": round(70 * u), "y": round(h * 0.445),
                "width": w - round(140 * u), "height": round(130 * u),
                "color": "#FFFFFF", "blend_mode": "difference", "rotation": -1.8,
                "start_sec": bar_t0, "end_sec": lc_end,
                "animations": [
                    {"property": "scale_x", "from": 0.0, "to": 1.0,
                     "start_sec": bar_t0, "end_sec": round(min(lt1, bar_t0 + 0.22), 3),
                     "easing": "ease_out_expo"},
                    {"property": "scale_y", "from": 1.65, "to": 1.0,
                     "start_sec": bar_t0, "end_sec": round(min(lt1, bar_t0 + 0.34), 3),
                     "easing": "ease_out_expo"},
                ],
            })
        layers.append({
            "type": "text", "name": f"bw_star_{idx}", "position": "absolute",
            "content": "★", "x": w * 0.5, "y": round(h * 0.87), "anchor": "center",
            "font_family": SANS, "font_size": round(30 * u), "font_weight": 700, "color": ink,
            "start_sec": lt0, "end_sec": lc_end,
        })
    return layers


# --------------------------------------------------------------------------- #
# 4. crimson_depth — Giant serif + glowing lead + polarized swap (#06)
# --------------------------------------------------------------------------- #

def build_crimson_depth_layers(lines: List[Dict[str, Any]], w: int, h: int, s0: float, s1: float, total: float) -> List[Dict[str, Any]]:
    u = min(w, h) / 1080.0
    layers: List[Dict[str, Any]] = []
    for idx, ln in enumerate(lines):
        lt0 = max(s0, float(ln["t0"]))
        lt1 = min(s1, float(ln["t1"]))
        if lt1 <= lt0:
            continue
        lead, hero = split_hero(ln["text"])
        huge_fs = round(min(360 * u, max(160 * u, (w * 0.90) / max(1, len(hero) * 0.86))))
        # Technique #21: Polarized swap of the exact same depth lockup mid-phrase (red/black -> black/white)
        mid = round((lt0 + lt1) * 0.5, 3)
        sub_phases = [(lt0, cut_end(mid, total), False), (mid, cut_end(lt1, total), True)] if (lt1 - lt0) >= 1.2 else [(lt0, cut_end(lt1, total), False)]
        for pi, (pt0, pt1, inverted) in enumerate(sub_phases):
            if not inverted:
                bg_layer = {
                    "type": "rect", "name": f"cr_bg_{idx}_{pi}", "position": "absolute",
                    "x": 0, "y": 0, "width": w, "height": h, "color": "#450000",
                    "gradient": {
                        "type": "radial", "cx": 0.5, "cy": 0.5, "r": 0.70,
                        "stops": [
                            {"offset": 0.0, "color": "#A30A0F"},
                            {"offset": 0.65, "color": "#450204"},
                            {"offset": 1.0, "color": "#0A0000"},
                        ],
                    },
                    "grain": 0.08, "grain_mode": "film", "vignette": 0.35,
                    "start_sec": pt0, "end_sec": pt1,
                }
                back_col, fg_col, fg_glow = "#0D0000", "#FFFFFF", "#FFFFFF"
            else:
                bg_layer = {
                    "type": "rect", "name": f"cr_bg_{idx}_{pi}", "position": "absolute",
                    "x": 0, "y": 0, "width": w, "height": h, "color": "#000000",
                    "grain": 0.07, "grain_mode": "film", "vignette": 0.45,
                    "start_sec": pt0, "end_sec": pt1,
                }
                back_col, fg_col, fg_glow = "#F4F4F0", "#FF242E", "#FF1E26"
            layers.append(bg_layer)
            layers.append({
                "type": "text", "name": f"cr_back_{idx}_{pi}", "position": "absolute",
                "content": hero.upper(), "x": w * 0.5, "y": h * 0.5, "anchor": "center",
                "max_width": round(w * 0.96, 1), "text_align": "center", "font_family": SERIF,
                "font_size": huge_fs, "font_weight": 700, "color": back_col,
                "opacity": 0.92 if not inverted else 0.80,
                "start_sec": pt0, "end_sec": pt1,
                "animations": [{"property": "scale", "from": 1.0 if not inverted else 1.08,
                                "to": 1.08 if not inverted else 1.02,
                                "start_sec": pt0, "end_sec": pt1, "easing": "ease_out_quad"}],
            })
            fg_layers = glow_text(
                f"cr_fg_{idx}_{pi}", (lead or hero).upper(), w * 0.5, h * 0.5,
                round(78 * u), fg_col, pt0, pt1,
                family=SANS, weight=700, max_width=w * 0.84, letter_spacing=6 * u,
                glow_color=fg_glow, glow_blur=20, glow_opacity=0.88,
            )
            if inverted and fg_layers:
                fg_layers[-1]["shadow"] = {"color": "#000000CC", "offset_x": 0, "offset_y": 0, "blur": round(16 * u)}
            layers.extend(fg_layers)
    return layers


# --------------------------------------------------------------------------- #
# 5. wall — Anchor-chain -90 deg spine + 3D tilted plane + motion_blur (#07)
# --------------------------------------------------------------------------- #

def build_wall_layers(lines: List[Dict[str, Any]], w: int, h: int, s0: float, s1: float, total: float) -> List[Dict[str, Any]]:
    u = min(w, h) / 1080.0
    layers: List[Dict[str, Any]] = [
        {"type": "rect", "name": "wall_bg", "position": "absolute",
         "x": 0, "y": 0, "width": w, "height": h, "color": "#000000",
         "start_sec": s0, "end_sec": cut_end(s1, total)}
    ]
    for idx, ln in enumerate(lines):
        lt0 = max(s0, float(ln["t0"]))
        lt1 = min(s1, float(ln["t1"]))
        if lt1 <= lt0:
            continue
        lc_end = cut_end(lt1, total)
        toks = ln["text"].upper().split()
        # Technique #15: Anchor-chain — previous line's last word can pivot into spine
        t_vert = toks[0] if toks else "HOLD"
        t_hero = toks[1] if len(toks) > 1 else (toks[0] if toks else "FAST")
        t_sub = " ".join(toks[2:]) if len(toks) > 2 else ""
        step = max(0.12, (lt1 - lt0) * 0.22)
        v_fs = round(122 * u)
        children: List[Dict[str, Any]] = [
            {
                "type": "container", "name": f"wall_vwrap_{idx}", "position": "absolute",
                "x": round(w * 0.06), "y": round(h * 0.40), "width": round(400 * u), "height": round(160 * u),
                "rotation": -90, "start_sec": lt0, "end_sec": lc_end,
                "animations": [
                    {"property": "rotation", "from": 0.0, "to": -90.0,
                     "start_sec": lt0, "end_sec": min(lt1, lt0 + step + 0.12), "easing": "ease_out_expo"},
                    {"property": "opacity", "from": 0.0, "to": 1.0,
                     "start_sec": lt0, "end_sec": min(lt1, lt0 + 0.10), "easing": "ease_out_expo"},
                ],
                "children": [{
                    "type": "text", "name": f"wall_v_{idx}", "position": "absolute",
                    "content": t_vert, "x": round(200 * u), "y": round(80 * u), "anchor": "center",
                    "max_width": round(390 * u), "text_align": "center",
                    "font_family": SANS, "font_size": v_fs, "font_weight": 700, "color": "#FFFFFF",
                }],
            },
            {
                "type": "text", "name": f"wall_h_{idx}", "position": "absolute",
                "content": t_hero, "x": round(w * 0.60), "y": round(h * 0.44), "anchor": "center",
                "max_width": round(w * 0.60), "text_align": "center", "font_family": SANS,
                "font_size": round(min(176 * u, max(108 * u, (w * 0.56) / max(1, len(t_hero) * 0.60)))),
                "font_weight": 700, "color": "#E63946",
                "start_sec": round(min(lt1 - 0.05, lt0 + step), 3), "end_sec": lc_end,
                "animations": [
                    {"property": "opacity", "from": 0.0, "to": 1.0,
                     "start_sec": round(min(lt1 - 0.05, lt0 + step), 3),
                     "end_sec": round(min(lt1, lt0 + step + 0.10), 3), "easing": "ease_out_expo"},
                    {"property": "scale", "from": 1.24, "to": 1.0,
                     "start_sec": round(min(lt1 - 0.05, lt0 + step), 3),
                     "end_sec": round(min(lt1, lt0 + step + 0.18), 3), "easing": "ease_out_expo"},
                ],
            },
        ]
        if t_sub:
            children.append({
                "type": "text", "name": f"wall_s_{idx}", "position": "absolute",
                "content": t_sub, "x": round(w * 0.60), "y": round(h * 0.57), "anchor": "center",
                "max_width": round(w * 0.58), "text_align": "center", "font_family": SANS,
                "font_size": round(52 * u), "font_weight": 700, "color": "#FFFFFF",
                "letter_spacing": round(5 * u),
                "start_sec": round(min(lt1 - 0.05, lt0 + step * 2), 3), "end_sec": lc_end,
                "animations": [{"property": "opacity", "from": 0.0, "to": 1.0,
                                "start_sec": round(min(lt1 - 0.05, lt0 + step * 2), 3),
                                "end_sec": round(min(lt1, lt0 + step * 2 + 0.10), 3), "easing": "ease_out_quad"}],
            })
        rx_a = 18.0 if idx % 2 == 0 else -14.0
        ry_a = -22.0 if idx % 2 == 0 else 20.0
        layers.append({
            "type": "container", "name": f"wall_3d_{idx}", "position": "absolute",
            "x": 0, "y": 0, "width": w, "height": h,
            "perspective": 920.0, "rotate_x": rx_a, "rotate_y": ry_a, "motion_blur": 0.45,
            "start_sec": lt0, "end_sec": lc_end,
            "animations": [
                {"property": "rotate_y", "from": ry_a * 1.15, "to": ry_a * 0.35,
                 "start_sec": lt0, "end_sec": lt1, "easing": "ease_out_quad"},
                {"property": "scale", "from": 0.94, "to": 1.06,
                 "start_sec": lt0, "end_sec": lt1, "easing": "ease_out_quad"},
            ],
            "children": children,
        })
    return layers


# --------------------------------------------------------------------------- #
# 6. card_echo — 3D tilted card over blurred echo + diagonal gloss sheen (#01, #05)
# --------------------------------------------------------------------------- #

def build_card_echo_layers(lines: List[Dict[str, Any]], w: int, h: int, meta: Dict[str, Any], s0: float, s1: float, total: float) -> List[Dict[str, Any]]:
    u = min(w, h) / 1080.0
    title = meta.get("title") or "Untitled Track"
    artist = meta.get("artist") or "Original"
    cw, ch = round(w * 0.78), round(h * 0.46)
    cx, cy = (w - cw) // 2, (h - ch) // 2
    layers: List[Dict[str, Any]] = [
        {
            "type": "rect", "name": "ce_bg", "position": "absolute",
            "x": 0, "y": 0, "width": w, "height": h, "color": "#2A0708",
            "gradient": {
                "type": "radial", "cx": 0.5, "cy": 0.5, "r": 0.85,
                "stops": [{"offset": 0.0, "color": "#6E1318"}, {"offset": 1.0, "color": "#160304"}],
            },
            "grain": 0.05, "grain_mode": "film", "vignette": 0.45,
            "start_sec": s0, "end_sec": cut_end(s1, total),
        },
        # Technique #23: Giant blurred echo of the card headline floating behind
        {
            "type": "text", "name": "ce_echo_title", "position": "absolute",
            "content": title.upper(), "x": w * 0.5, "y": round(h * 0.24), "anchor": "center",
            "max_width": w * 0.96, "text_align": "center", "font_family": SANS,
            "font_size": round(118 * u), "font_weight": 700, "color": "#FFFFFF",
            "opacity": 0.20, "blur": 14.0,
            "start_sec": s0, "end_sec": cut_end(s1, total),
            "animations": [{"property": "scale", "from": 1.0, "to": 1.08,
                            "start_sec": s0, "end_sec": s1, "easing": "ease_out_quad"}],
        },
    ]

    card_children: List[Dict[str, Any]] = [
        {
            "type": "rect", "name": "ce_card_face", "position": "absolute",
            "x": 0, "y": 0, "width": cw, "height": ch, "radius": round(28 * u),
            "color": "#C81E24",
            "gradient": {
                "type": "linear", "angle": 135,
                "stops": [{"offset": 0.0, "color": "#DF2A30"}, {"offset": 1.0, "color": "#9B1117"}],
            },
            "shadow": {"color": "#00000099", "offset_x": 0, "offset_y": round(22 * u), "blur": round(40 * u)},
        },
        # Minimal unbranded cover badge
        {
            "type": "rect", "name": "ce_badge", "position": "absolute",
            "x": round(44 * u), "y": round(44 * u), "width": round(76 * u), "height": round(76 * u),
            "radius": round(14 * u), "color": "#1E0506",
            "gradient": {
                "type": "radial", "cx": 0.5, "cy": 0.5, "r": 0.65,
                "stops": [{"offset": 0.0, "color": "#FF9B85"}, {"offset": 1.0, "color": "#260506"}],
            },
        },
        {
            "type": "text", "name": "ce_title", "position": "absolute",
            "content": title, "x": round(140 * u), "y": round(52 * u),
            "max_width": round(cw - 184 * u), "font_family": SANS,
            "font_size": round(32 * u), "font_weight": 700, "color": "#FFFFFF",
        },
        {
            "type": "text", "name": "ce_artist", "position": "absolute",
            "content": artist, "x": round(140 * u), "y": round(90 * u),
            "max_width": round(cw - 184 * u), "font_family": SANS,
            "font_size": round(24 * u), "font_weight": 700, "color": "#FFFFFFAA",
        },
        # Technique #24: Diagonal glossy specular sheen sweep across card surface
        {
            "type": "rect", "name": "ce_sheen", "position": "absolute",
            "x": round(-cw * 0.35), "y": round(-ch * 0.25),
            "width": round(180 * u), "height": round(ch * 1.5),
            "color": "#FFFFFF00", "blend_mode": "screen", "rotation": 22.0,
            "gradient": {
                "type": "linear", "angle": 0,
                "stops": [
                    {"offset": 0.0, "color": "#FFFFFF00"},
                    {"offset": 0.5, "color": "#FFFFFF58"},
                    {"offset": 1.0, "color": "#FFFFFF00"},
                ],
            },
            "animations": [{"property": "x", "from": round(-cw * 0.35), "to": round(cw * 1.15),
                            "start_sec": s0, "end_sec": s1, "easing": "ease_in_out_quad"}],
        },
    ]

    fs = round(50 * u)
    for idx, ln in enumerate(lines):
        lt0 = max(s0, float(ln["t0"]))
        lt1 = min(s1, float(ln["t1"]))
        if lt1 <= lt0:
            continue
        words = ln.get("words") or [{"text": tok, "t0": lt0, "t1": lt1} for tok in ln["text"].split()]
        word_children = []
        for wi, wd in enumerate(words):
            wt0, wt1 = max(lt0, float(wd["t0"])), min(lt1, float(wd["t1"]))
            word_children.append({
                "type": "text", "name": f"ce_w_{idx}_{wi}", "content": wd["text"],
                "font_family": SANS, "font_size": fs, "font_weight": 700, "color": "#FFFFFF",
                "max_width": word_box_w(wd["text"], fs, cw - 88 * u, 20 * u, 0.72),
                "opacity": 0.28,
                "animations": [{
                    "property": "opacity",
                    "keyframes": dedup_kfs([
                        {"time": round(lt0, 3), "value": 0.28},
                        {"time": round(max(lt0, wt0 - 0.01), 3), "value": 0.28},
                        {"time": round(min(wt1, wt0 + 0.08), 3), "value": 1.0, "easing": "ease_out_quad"},
                    ]),
                }],
            })
        card_children.append({
            "type": "container", "name": f"ce_line_{idx}", "position": "absolute",
            "x": round(44 * u), "y": round(182 * u), "width": cw - round(88 * u), "height": round(ch - 220 * u),
            "layout": {"direction": "row", "flex_wrap": True, "justify_content": "start",
                       "align_items": "center", "column_gap": round(14 * u), "row_gap": round(8 * u)},
            "start_sec": lt0, "end_sec": cut_end(lt1, total),
            "children": word_children,
        })

    layers.append({
        "type": "container", "name": "ce_card_3d", "position": "absolute",
        "x": cx, "y": cy, "width": cw, "height": ch, "clip": True, "radius": round(28 * u),
        "perspective": 980.0, "rotate_x": 8.0, "rotate_y": -14.0,
        "start_sec": s0, "end_sec": cut_end(s1, total),
        "animations": [
            {"property": "rotate_y", "from": -16.0, "to": 10.0,
             "start_sec": s0, "end_sec": s1, "easing": "ease_in_out_quad"},
            {"property": "scale", "from": 0.94, "to": 1.04,
             "start_sec": s0, "end_sec": s1, "easing": "ease_out_quad"},
        ],
        "children": card_children,
    })
    return layers


# --------------------------------------------------------------------------- #
# 7. crt_poster — Justified variable line sizing + fixed-slot reveal + scanlines (#10)
# --------------------------------------------------------------------------- #

def write_scanlines_svg(out_dir: Path, w: int, h: int) -> str:
    step = max(6, h // 150)
    svg_path = out_dir / "assets" / "crt_scanlines.svg"
    svg_path.parent.mkdir(parents=True, exist_ok=True)
    cmds = " ".join(f"M0 {y}h{w}v2H0z" for y in range(0, h, step))
    svg_path.write_text(
        f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {w} {h}">'
        f'<path d="{cmds}" fill="#000000" opacity="0.22"/></svg>',
        encoding="utf-8",
    )
    return "assets/crt_scanlines.svg"


def build_crt_poster_layers(lines: List[Dict[str, Any]], w: int, h: int, s0: float, s1: float, total: float, out_dir: Path) -> List[Dict[str, Any]]:
    u = min(w, h) / 1080.0
    scan_src = write_scanlines_svg(out_dir, w, h)
    layers: List[Dict[str, Any]] = [
        {
            "type": "rect", "name": "crt_bg", "position": "absolute",
            "x": 0, "y": 0, "width": w, "height": h, "color": "#182224",
            "gradient": {
                "type": "linear", "angle": 90,
                "stops": [
                    {"offset": 0.0, "color": "#38423B"},
                    {"offset": 0.55, "color": "#1F2B2C"},
                    {"offset": 1.0, "color": "#090D0E"},
                ],
            },
            "grain": 0.08, "grain_mode": "film", "vignette": 0.62,
            "start_sec": s0, "end_sec": cut_end(s1, total),
        },
        {
            "type": "rect", "name": "crt_horizon", "position": "absolute",
            "x": 0, "y": round(h * 0.84), "width": w, "height": round(3 * u),
            "color": "#F2F0DC28",
            "start_sec": s0, "end_sec": cut_end(s1, total),
        },
    ]
    for idx, ln in enumerate(lines):
        lt0 = max(s0, float(ln["t0"]))
        lt1 = min(s1, float(ln["t1"]))
        if lt1 <= lt0:
            continue
        lc_end = cut_end(lt1, total)
        toks = ln["text"].upper().split()
        # Technique #9: Justified variable line sizing — short rows scale HUGE, long rows fit cleanly
        rows: List[str] = []
        if len(toks) <= 2:
            rows = toks
        elif len(toks) <= 4:
            rows = [" ".join(toks[:2]), toks[2], " ".join(toks[3:])] if len(toks[2]) <= 4 else [" ".join(toks[:2]), " ".join(toks[2:])]
        else:
            mid = len(toks) // 2
            rows = [" ".join(toks[:mid]), toks[mid], " ".join(toks[mid + 1:])]
        rows = [r for r in rows if r]
        row_sizes = [round(min(220 * u, max(92 * u, (w * 0.84) / max(1, len(r) * 0.66)))) for r in rows]
        total_h = sum(round(fs * 1.04) for fs in row_sizes)
        cur_y = round(h * 0.5 - total_h * 0.5)
        for ri, (row, fs) in enumerate(zip(rows, row_sizes)):
            rt0 = round(min(lt1 - 0.08, lt0 + ri * 0.18), 3)
            cy = cur_y + round(fs * 0.52)
            layers.append({
                "type": "text", "name": f"crt_r_{idx}_{ri}", "position": "absolute",
                "content": row, "x": w * 0.5, "y": cy,
                "anchor": "center", "max_width": w * 0.92, "text_align": "center",
                "font_family": DISPLAY, "font_size": fs, "font_weight": 900,
                "color": "#F2F0DC", "letter_spacing": round(2 * u),
                "start_sec": rt0, "end_sec": lc_end,
                "animations": [{"property": "opacity", "from": 0.0, "to": 1.0,
                                "start_sec": rt0, "end_sec": round(min(lt1, rt0 + 0.08), 3),
                                "easing": "ease_out_quad"}],
            })
            cur_y += round(fs * 1.04)
    layers.append({
        "type": "svg", "name": "crt_scanlines", "position": "absolute",
        "src": scan_src, "x": 0, "y": 0, "width": w, "height": h,
        "start_sec": s0, "end_sec": cut_end(s1, total),
    })
    return layers


def build_section(style: str, lines: List[Dict[str, Any]], w: int, h: int, meta: Dict[str, Any], s0: float, s1: float, total: float, out_dir: Path) -> List[Dict[str, Any]]:
    if style == "frost":
        return build_frost_layers(lines, w, h, meta, s0, s1, total)
    if style == "neon":
        return build_neon_layers(lines, w, h, s0, s1, total)
    if style == "bw_invert":
        return build_bw_invert_layers(lines, w, h, s0, s1, total)
    if style == "crimson_depth":
        return build_crimson_depth_layers(lines, w, h, s0, s1, total)
    if style == "wall":
        return build_wall_layers(lines, w, h, s0, s1, total)
    if style == "card_echo":
        return build_card_echo_layers(lines, w, h, meta, s0, s1, total)
    if style == "crt_poster":
        return build_crt_poster_layers(lines, w, h, s0, s1, total, out_dir)
    raise ValueError(f"Unsupported lyric style '{style}'. Valid: {STYLES}")


def copy_fonts(out_dir: Path) -> List[str]:
    src_dir = Path(__file__).resolve().parents[1] / "assets" / "fonts"
    dst_dir = out_dir / "assets" / "fonts"
    dst_dir.mkdir(parents=True, exist_ok=True)
    refs: List[str] = []
    for fname in FONT_FILES:
        src = src_dir / fname
        if src.is_file():
            dst = dst_dir / fname
            if not dst.is_file():
                shutil.copy2(src, dst)
            refs.append(f"assets/fonts/{fname}")
    return refs


def parse_size(s: str) -> Tuple[int, int]:
    parts = s.lower().replace("×", "x").split("x")
    if len(parts) != 2:
        raise ValueError(f"Invalid size '{s}', expected WxH")
    return int(parts[0]) & ~1, int(parts[1]) & ~1


def compile_scene(
    spec: Dict[str, Any],
    out_dir: Path,
    *,
    style: Optional[str] = None,
    size: Optional[str] = None,
    fps: int = 30,
    audio: Optional[str] = None,
    loudnorm_out: Optional[str] = None,
) -> Path:
    out_dir.mkdir(parents=True, exist_ok=True)
    w, h = parse_size(size or str(spec.get("size", "1080x1080")))
    fps = int(spec.get("fps", fps))
    fonts = copy_fonts(out_dir)

    audio_src = audio or spec.get("audio")
    audio_dur = probe_duration(audio_src) if audio_src else 0.0
    if audio_src and loudnorm_out:
        ln_path = Path(loudnorm_out)
        ln_path.parent.mkdir(parents=True, exist_ok=True)
        loudnorm_stereo(audio_src, str(ln_path))
        audio_src = str(ln_path)

    if "sections" in spec:
        sections = spec["sections"]
        total_dur = round(
            audio_dur if audio_dur > 0 else max(float(sec["t1"]) for sec in sections),
            3,
        )
    else:
        chosen = style or spec.get("style", "frost")
        lines = spec.get("lines") or []
        total_dur = round(
            audio_dur if audio_dur > 0 else float(spec.get("duration_secs") or (lines[-1]["t1"] if lines else 4.0)),
            3,
        )
        sections = [{"style": chosen, "t0": 0.0, "t1": total_dur, "lines": lines}]

    meta = {"title": spec.get("title", ""), "artist": spec.get("artist", "")}
    layers: List[Dict[str, Any]] = []
    for sec in sections:
        sec_style = sec["style"]
        s0, s1 = float(sec["t0"]), min(total_dur, float(sec["t1"]))
        if s1 <= s0:
            continue
        layers.extend(build_section(sec_style, sec["lines"], w, h, meta, s0, s1, total_dur, out_dir))

    scene: Dict[str, Any] = {
        "schema_version": "1.2",
        "canvas": {"width": w, "height": h, "fps": fps, "duration_secs": total_dur, "background": "#000000"},
        "fonts": fonts,
        "layers": layers,
    }
    if audio_src:
        scene["audio"] = [{
            "src": os.path.relpath(os.path.abspath(audio_src), os.path.abspath(out_dir)),
            "volume": 1.0,
            "trim_end_sec": total_dur,
        }]
    scene_path = out_dir / "scene.json"
    scene_path.write_text(json.dumps(scene, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
    return scene_path


def main(argv: List[str]) -> int:
    ap = argparse.ArgumentParser(description="Compile .lrc or lyric spec JSON into a multi-technique rustren scene")
    ap.add_argument("input", help="Path to .lrc file or lyric spec .json")
    ap.add_argument("--style", choices=STYLES, default=None, help="Preset style (for .lrc or single-style JSON)")
    ap.add_argument("--size", default=None, help="Canvas size WxH (default 1080x1080)")
    ap.add_argument("--fps", type=int, default=30)
    ap.add_argument("--title", default="")
    ap.add_argument("--artist", default="")
    ap.add_argument("--audio", default=None, help="Stereo audio file (.wav/.mp3/.m4a)")
    ap.add_argument("--loudnorm", default=None, help="Write stereo 44.1 kHz -14 LUFS WAV here")
    ap.add_argument("--out-dir", "-o", required=True, help="Output project directory")
    args = ap.parse_args(argv)

    inp = Path(args.input)
    audio_dur = probe_duration(args.audio) if args.audio else 0.0
    if inp.suffix.lower() == ".lrc":
        spec = parse_lrc(inp.read_text(encoding="utf-8"), audio_dur=audio_dur)
    else:
        spec = json.loads(inp.read_text(encoding="utf-8"))
    if args.title:
        spec["title"] = args.title
    if args.artist:
        spec["artist"] = args.artist

    scene_path = compile_scene(
        spec, Path(args.out_dir),
        style=args.style, size=args.size, fps=args.fps,
        audio=args.audio, loudnorm_out=args.loudnorm,
    )
    print(f"lyric-video: wrote {scene_path}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
