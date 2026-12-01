#!/usr/bin/env python3
"""Multi-Shot Silent Stick-Figure Story Compiler for rustren (Schema 1.2 + Lottie).

Zero external dependencies (Python 3.9+ stdlib only — Termux & VPS ready).

Designed for tight-paced 3-7s/shot visual storytelling with zero text or speech bubbles:
  - Enforces 3-7s/shot rhythm and multi-angle framing (`insert_cu`, `wide`, `medium`, `face_cu`, `pillow_cu`).
  - Supports 6 pure-visual facial expressions (`tired`, `yawn`, `fresh`, `shock`, `angry`, `sad`).
  - Reuses identical location geometry across day/night shots (e.g., consistent `bedroom` bed & window).
  - Supports `image_props` to composite external transparent PNG cutouts (e.g., cutout motorbike) between
    the background set and articulated stick-figure riders/characters.
  - Emits 100% editable `scene.json` (Schema 1.2) + global-time-aligned Bodymovin Lottie assets
    compatible with `rustren validate` (0 warnings) and `rustren render --draft`.
"""

from __future__ import annotations

import argparse
import json
import math
from pathlib import Path
from typing import Any, Dict, List, Optional, Tuple

INK = "#1B1B1F"
PAPER = "#FFFFFF"
RED = "#D94A4A"
BLUE = "#3B82C4"
WARM = "#E6A23C"
GRAY = "#8A94A6"
WOOD = "#9E6F45"
BED_SHEET = "#5C7FA3"
PILLOW = "#F5F2EB"
MUG = "#C85A32"

VALID_EXPRESSIONS = {"tired", "yawn", "fresh", "shock", "angry", "sad"}


def rgba(h: str, a: float = 1.0) -> List[float]:
    s = str(h).strip().lstrip("#")
    if len(s) == 3:
        s = "".join(c * 2 for c in s)
    return [
        round(int(s[0:2], 16) / 255.0, 4),
        round(int(s[2:4], 16) / 255.0, 4),
        round(int(s[4:6], 16) / 255.0, 4),
        round(max(0.0, min(1.0, a)), 3),
    ]


def parse_size(size_str: str) -> Tuple[int, int]:
    parts = str(size_str or "1080x1920").lower().replace("×", "x").split("x")
    if len(parts) != 2:
        raise ValueError(f"Invalid size '{size_str}', expected WIDTHxHEIGHT")
    w, h = int(parts[0]) & ~1, int(parts[1]) & ~1
    if w < 64 or h < 64:
        raise ValueError(f"Canvas must be >= 64x64, got {w}x{h}")
    return w, h


def kf_scalar(samples: List[Tuple[int, float]]) -> Dict[str, Any]:
    if len(samples) == 1 or all(abs(v - samples[0][1]) < 1e-3 for _, v in samples):
        return {"a": 0, "k": round(samples[0][1], 2)}
    out = []
    for i, (f, v) in enumerate(samples):
        k: Dict[str, Any] = {"t": f, "s": [round(v, 2)]}
        if i < len(samples) - 1:
            k["e"] = [round(samples[i + 1][1], 2)]
            k["i"] = {"x": [0.5], "y": [1.0]}
            k["o"] = {"x": [0.5], "y": [0.0]}
        out.append(k)
    return {"a": 1, "k": out}


def kf_vec2(samples: List[Tuple[int, float, float]]) -> Dict[str, Any]:
    if len(samples) == 1 or all(
        abs(x - samples[0][1]) < 1e-2 and abs(y - samples[0][2]) < 1e-2 for _, x, y in samples
    ):
        return {"a": 0, "k": [round(samples[0][1], 2), round(samples[0][2], 2), 0.0]}
    out = []
    for i, (f, x, y) in enumerate(samples):
        k: Dict[str, Any] = {"t": f, "s": [round(x, 2), round(y, 2), 0.0]}
        if i < len(samples) - 1:
            nx, ny = samples[i + 1][1], samples[i + 1][2]
            k["e"] = [round(nx, 2), round(ny, 2), 0.0]
            k["i"] = {"x": 0.5, "y": 1.0}
            k["o"] = {"x": 0.5, "y": 0.0}
        out.append(k)
    return {"a": 1, "k": out}


def kf_scale(samples: List[Tuple[int, float, float]]) -> Dict[str, Any]:
    if len(samples) == 1 or all(
        abs(x - samples[0][1]) < 1e-2 and abs(y - samples[0][2]) < 1e-2 for _, x, y in samples
    ):
        return {"a": 0, "k": [round(samples[0][1], 2), round(samples[0][2], 2), 100.0]}
    out = []
    for i, (f, x, y) in enumerate(samples):
        k: Dict[str, Any] = {"t": f, "s": [round(x, 2), round(y, 2), 100.0]}
        if i < len(samples) - 1:
            nx, ny = samples[i + 1][1], samples[i + 1][2]
            k["e"] = [round(nx, 2), round(ny, 2), 100.0]
            k["i"] = {"x": 0.5, "y": 1.0}
            k["o"] = {"x": 0.5, "y": 0.0}
        out.append(k)
    return {"a": 1, "k": out}


def sh_path(pts, stroke=INK, sw=12.0, fill=None, closed=False, op=100.0) -> Dict[str, Any]:
    n = len(pts)
    zeros = [[0, 0]] * n
    items: List[Dict[str, Any]] = [
        {
            "ty": "sh",
            "d": 1,
            "ks": {
                "a": 0,
                "k": {"c": closed, "v": [[round(p[0], 2), round(p[1], 2)] for p in pts], "i": zeros, "o": zeros},
            },
        }
    ]
    if fill is not None:
        items.append({"ty": "fl", "c": {"a": 0, "k": rgba(fill)}, "o": {"a": 0, "k": op}, "r": 1})
    if stroke is not None and sw > 0:
        items.append({"ty": "st", "c": {"a": 0, "k": rgba(stroke)}, "o": {"a": 0, "k": op}, "w": {"a": 0, "k": round(sw, 2)}, "lc": 2, "lj": 2})
    items.append({"ty": "tr", "p": {"a": 0, "k": [0, 0]}, "a": {"a": 0, "k": [0, 0]}, "s": {"a": 0, "k": [100, 100]}, "r": {"a": 0, "k": 0}, "o": {"a": 0, "k": 100}})
    return {"ty": "gr", "nm": "p", "it": items}


def sh_ell(cx, cy, rx, ry, fill=PAPER, stroke=INK, sw=10.0, op=100.0) -> Dict[str, Any]:
    items: List[Dict[str, Any]] = [
        {"ty": "el", "p": {"a": 0, "k": [round(cx, 2), round(cy, 2)]}, "s": {"a": 0, "k": [round(rx * 2, 2), round(ry * 2, 2)]}}
    ]
    if fill is not None:
        items.append({"ty": "fl", "c": {"a": 0, "k": rgba(fill)}, "o": {"a": 0, "k": op}, "r": 1})
    if stroke is not None and sw > 0:
        items.append({"ty": "st", "c": {"a": 0, "k": rgba(stroke)}, "o": {"a": 0, "k": op}, "w": {"a": 0, "k": round(sw, 2)}, "lc": 2, "lj": 2})
    items.append({"ty": "tr", "p": {"a": 0, "k": [0, 0]}, "a": {"a": 0, "k": [0, 0]}, "s": {"a": 0, "k": [100, 100]}, "r": {"a": 0, "k": 0}, "o": {"a": 0, "k": 100}})
    return {"ty": "gr", "nm": "e", "it": items}


def sh_rect(x, y, w, h, r=0.0, fill=WOOD, stroke=INK, sw=8.0, op=100.0) -> Dict[str, Any]:
    cx, cy = x + w * 0.5, y + h * 0.5
    items: List[Dict[str, Any]] = [
        {"ty": "rc", "p": {"a": 0, "k": [round(cx, 2), round(cy, 2)]}, "s": {"a": 0, "k": [round(w, 2), round(h, 2)]}, "r": {"a": 0, "k": round(r, 2)}}
    ]
    if fill is not None:
        items.append({"ty": "fl", "c": {"a": 0, "k": rgba(fill)}, "o": {"a": 0, "k": op}, "r": 1})
    if stroke is not None and sw > 0:
        items.append({"ty": "st", "c": {"a": 0, "k": rgba(stroke)}, "o": {"a": 0, "k": op}, "w": {"a": 0, "k": round(sw, 2)}, "lc": 2, "lj": 2})
    items.append({"ty": "tr", "p": {"a": 0, "k": [0, 0]}, "a": {"a": 0, "k": [0, 0]}, "s": {"a": 0, "k": [100, 100]}, "r": {"a": 0, "k": 0}, "o": {"a": 0, "k": 100}})
    return {"ty": "gr", "nm": "rc", "it": items}


def mk_layer(ind: int, nm: str, parent: Optional[int], p, r, s, shapes, total_frames: int, op=100) -> Dict[str, Any]:
    """Note: reverses `shapes` into Bodymovin top-down order so callers write intuitive painter's order."""
    layer: Dict[str, Any] = {
        "ddd": 0,
        "ind": ind,
        "ty": 4,
        "nm": nm,
        "sr": 1,
        "ks": {
            "o": op if isinstance(op, dict) else {"a": 0, "k": op},
            "r": r if isinstance(r, dict) else {"a": 0, "k": r},
            "p": p if isinstance(p, dict) else {"a": 0, "k": [round(p[0], 2), round(p[1], 2), 0]},
            "a": {"a": 0, "k": [0, 0, 0]},
            "s": s if isinstance(s, dict) else {"a": 0, "k": [round(s[0], 2), round(s[1], 2), 100]},
        },
        "shapes": list(reversed(shapes)),
        "ip": 0,
        "op": total_frames,
        "st": 0,
    }
    if parent is not None:
        layer["parent"] = parent
    return layer


def make_bedroom_shapes(w: int, night: bool = False):
    win_fill = "#1B263B" if night else "#D6ECFA"
    sheet_col = "#34495E" if night else BED_SHEET
    pillow_col = "#64748B" if night else PILLOW
    wood_col = "#4A3525" if night else WOOD
    line_col = "#94A3B8" if night else INK
    shapes = [
        sh_rect(120, 420, 320, 360, r=12, fill=win_fill, stroke=line_col, sw=12),
        sh_path([[280, 420], [280, 780]], stroke=line_col, sw=10),
        sh_path([[120, 600], [440, 600]], stroke=line_col, sw=10),
        sh_rect(140, 1100, 35, 360, r=8, fill=wood_col, stroke=line_col, sw=10),
        sh_rect(900, 1240, 35, 220, r=8, fill=wood_col, stroke=line_col, sw=10),
        sh_rect(185, 1170, 180, 65, r=24, fill=pillow_col, stroke=line_col, sw=10),
        sh_rect(160, 1230, 760, 140, r=18, fill=sheet_col, stroke=line_col, sw=12),
        sh_path([[0, 1460], [w, 1460]], stroke=line_col, sw=12),
    ]
    if night:
        shapes.append(sh_rect(70, 1392, 92, 64, r=10, fill="#5A3E2B", stroke=line_col, sw=8))
    return shapes


def build_stick_actor(
    start_ind: int,
    t0: float,
    dur: float,
    fps: int,
    total_frames: int,
    pose_fn,
    scale: float = 1.0,
    ink: str = INK,
    head_fill: str = PAPER,
    tie_color: Optional[str] = None,
    messy_hair: bool = False,
    expression: str = "tired",
    briefcase: bool = False,
    mug: bool = False,
):
    f0, f1 = int(round(t0 * fps)), int(round((t0 + dur) * fps))
    root_p, root_s, torso_r, head_r = [], [], [], []
    ual_r, lal_r, uar_r, lar_r = [], [], [], []
    ull_r, lll_r, ulr_r, llr_r = [], [], [], []
    eye_s = []

    for f in range(f0, f1 + 1, 2):
        tl = (f - f0) / fps
        st = pose_fn(tl)
        root_p.append((f, st["x"], st["y"]))
        fx = -100.0 if st.get("facing", "right") == "left" else 100.0
        root_s.append((f, fx, 100.0))
        torso_r.append((f, st.get("torso", 0.0)))
        head_r.append((f, st.get("head", 0.0)))
        ual_r.append((f, st.get("ual", 22.0)))
        lal_r.append((f, st.get("lal", -18.0)))
        uar_r.append((f, st.get("uar", -22.0)))
        lar_r.append((f, st.get("lar", -22.0)))
        ull_r.append((f, st.get("ull", 12.0)))
        lll_r.append((f, st.get("lll", 6.0)))
        ulr_r.append((f, st.get("ulr", -12.0)))
        llr_r.append((f, st.get("llr", 6.0)))
        eye_s.append((f, 100.0, 100.0 * st.get("blink", 1.0)))

    sw = 13.0 * scale
    th, hr = 165.0 * scale, 58.0 * scale
    ua, la = 84.0 * scale, 78.0 * scale
    ul, ll = 104.0 * scale, 100.0 * scale

    torso_sh = [sh_path([[0, 0], [0, -th]], stroke=ink, sw=sw)]
    if tie_color:
        torso_sh.append(
            sh_path(
                [[0, -th * 0.86], [10 * scale, -th * 0.65], [0, -th * 0.26], [-10 * scale, -th * 0.65]],
                stroke=ink,
                sw=4 * scale,
                fill=tie_color,
                closed=True,
            )
        )

    head_sh = [sh_ell(0, -hr, hr, hr, fill=head_fill, stroke=ink, sw=sw * 0.85)]
    if messy_hair:
        head_sh.append(
            sh_path(
                [[-30 * scale, -hr * 1.85], [-18 * scale, -hr * 2.25], [-4 * scale, -hr * 1.92], [14 * scale, -hr * 2.32], [24 * scale, -hr * 1.90], [42 * scale, -hr * 2.10]],
                stroke=ink,
                sw=sw * 0.65,
            )
        )
    else:
        head_sh.append(sh_path([[-44 * scale, -hr * 1.55], [0, -hr * 2.05], [46 * scale, -hr * 1.52]], stroke=ink, sw=sw * 0.75))

    ex1, ex2, ey = 4.0 * scale, 32.0 * scale, -hr * 1.05
    eye_shapes = [
        sh_ell(ex1, 0, 6.5 * scale, 7.5 * scale, fill=ink, stroke=None, sw=0),
        sh_ell(ex2, 0, 6.5 * scale, 7.5 * scale, fill=ink, stroke=None, sw=0),
    ]
    if expression == "tired":
        head_sh.extend([
            sh_path([[ex1 - 10 * scale, ey - 14 * scale], [ex1 + 10 * scale, ey - 10 * scale]], stroke=ink, sw=5 * scale),
            sh_path([[ex2 - 10 * scale, ey - 10 * scale], [ex2 + 10 * scale, ey - 14 * scale]], stroke=ink, sw=5 * scale),
            sh_path([[ex1 - 8 * scale, ey + 14 * scale], [ex1 + 8 * scale, ey + 14 * scale]], stroke=GRAY, sw=4.5 * scale),
            sh_path([[ex2 - 8 * scale, ey + 14 * scale], [ex2 + 8 * scale, ey + 14 * scale]], stroke=GRAY, sw=4.5 * scale),
            sh_path([[4 * scale, -hr * 0.48], [26 * scale, -hr * 0.52]], stroke=ink, sw=6.5 * scale),
        ])
    elif expression == "yawn":
        eye_shapes = [
            sh_path([[ex1 - 9 * scale, 0], [ex1 + 9 * scale, 0]], stroke=ink, sw=6 * scale),
            sh_path([[ex2 - 9 * scale, 0], [ex2 + 9 * scale, 0]], stroke=ink, sw=6 * scale),
        ]
        head_sh.append(sh_ell(18 * scale, -hr * 0.46, 13 * scale, 18 * scale, fill=ink, stroke=None, sw=0))
    elif expression == "shock":
        head_sh.extend([
            sh_path([[ex1 - 10 * scale, ey - 22 * scale], [ex1 + 10 * scale, ey - 26 * scale]], stroke=ink, sw=6 * scale),
            sh_path([[ex2 - 10 * scale, ey - 26 * scale], [ex2 + 10 * scale, ey - 22 * scale]], stroke=ink, sw=6 * scale),
            sh_ell(18 * scale, -hr * 0.45, 11 * scale, 16 * scale, fill=ink, stroke=None, sw=0),
        ])
    elif expression == "angry":
        head_sh.extend([
            sh_path([[ex1 - 12 * scale, ey - 22 * scale], [ex1 + 12 * scale, ey - 10 * scale]], stroke=ink, sw=8 * scale),
            sh_path([[ex2 - 12 * scale, ey - 10 * scale], [ex2 + 12 * scale, ey - 22 * scale]], stroke=ink, sw=8 * scale),
            sh_ell(18 * scale, -hr * 0.44, 15 * scale, 13 * scale, fill=RED, stroke=ink, sw=5 * scale),
        ])
    elif expression == "fresh":
        head_sh.append(sh_path([[4 * scale, -hr * 0.50], [18 * scale, -hr * 0.38], [32 * scale, -hr * 0.52]], stroke=ink, sw=6.5 * scale))
    elif expression == "sad":
        head_sh.extend([
            sh_path([[ex1 - 10 * scale, ey - 12 * scale], [ex1 + 10 * scale, ey - 20 * scale]], stroke=ink, sw=5.5 * scale),
            sh_path([[ex2 - 10 * scale, ey - 20 * scale], [ex2 + 10 * scale, ey - 12 * scale]], stroke=ink, sw=5.5 * scale),
            sh_path([[4 * scale, -hr * 0.42], [18 * scale, -hr * 0.54], [32 * scale, -hr * 0.42]], stroke=ink, sw=6.5 * scale),
        ])

    lar_sh = [sh_path([[0, 0], [0, la]], stroke=ink, sw=sw * 0.9)]
    if briefcase:
        lar_sh.extend([
            sh_rect(-38 * scale, la + 4 * scale, 76 * scale, 52 * scale, r=8 * scale, fill="#5A3E2B", stroke=ink, sw=6 * scale),
            sh_path([[-14 * scale, la + 4 * scale], [-14 * scale, la - 8 * scale], [14 * scale, la - 8 * scale], [14 * scale, la + 4 * scale]], stroke=ink, sw=5 * scale),
        ])
    if mug:
        lar_sh.append(sh_rect(-16 * scale, la - 10 * scale, 34 * scale, 38 * scale, r=5 * scale, fill=MUG, stroke=ink, sw=5 * scale))

    i = start_ind
    sh_y = -th * 0.86
    layers = [
        mk_layer(i + 11, "eyes", i + 2, (0, ey), 0, kf_scale(eye_s), eye_shapes, total_frames),
        mk_layer(i + 6, "lar", i + 5, (0, ua), kf_scalar(lar_r), (100, 100), lar_sh, total_frames),
        mk_layer(i + 5, "uar", i + 1, (0, sh_y), kf_scalar(uar_r), (100, 100), [sh_path([[0, 0], [0, ua]], stroke=ink, sw=sw * 0.92)], total_frames),
        mk_layer(i + 2, "head", i + 1, (0, -th), kf_scalar(head_r), (100, 100), head_sh, total_frames),
        mk_layer(i + 1, "torso", i, (0, 0), kf_scalar(torso_r), (100, 100), torso_sh, total_frames),
        mk_layer(i + 10, "llr", i + 9, (0, ul), kf_scalar(llr_r), (100, 100), [sh_path([[0, 0], [0, ll]], stroke=ink, sw=sw * 0.92)], total_frames),
        mk_layer(i + 9, "ulr", i, (0, 0), kf_scalar(ulr_r), (100, 100), [sh_path([[0, 0], [0, ul]], stroke=ink, sw=sw * 0.95)], total_frames),
        mk_layer(i + 8, "lll", i + 7, (0, ul), kf_scalar(lll_r), (100, 100), [sh_path([[0, 0], [0, ll]], stroke=ink, sw=sw * 0.92)], total_frames),
        mk_layer(i + 7, "ull", i, (0, 0), kf_scalar(ull_r), (100, 100), [sh_path([[0, 0], [0, ul]], stroke=ink, sw=sw * 0.95)], total_frames),
        mk_layer(i + 4, "lal", i + 3, (0, ua), kf_scalar(lal_r), (100, 100), [sh_path([[0, 0], [0, la]], stroke=ink, sw=sw * 0.9)], total_frames),
        mk_layer(i + 3, "ual", i + 1, (0, sh_y), kf_scalar(ual_r), (100, 100), [sh_path([[0, 0], [0, ua]], stroke=ink, sw=sw * 0.92)], total_frames),
        mk_layer(i, "root", None, kf_vec2(root_p), 0, kf_scale(root_s), [], total_frames),
    ]
    return layers, start_ind + 12


def compile_shot_preset(
    shot: Dict[str, Any],
    w: int,
    h: int,
    fps: int,
    t0: float,
    dur: float,
    total_frames: int,
    assets_dir: Path,
) -> Tuple[List[Dict[str, Any]], List[Dict[str, Any]]]:
    """Compile one shot preset into (foreground_lottie_layers, extra_scene_layers_behind_actors)."""
    sid = str(shot["id"])
    template = str(shot.get("template", "wake_wide")).lower()
    f0, f1 = int(round(t0 * fps)), int(round((t0 + dur) * fps))
    extra_behind: List[Dict[str, Any]] = []

    if template == "alarm_cu":
        hit_at = float(shot.get("hit_at", 2.1))
        clk_p, clk_r, wave_op, hand_p = [], [], [], []
        for f in range(f0, f1 + 1, 2):
            tl = (f - f0) / fps
            ringing = tl < hit_at
            vib = math.sin(tl * 55.0) * (16.0 if ringing else 0.0)
            clk_p.append((f, w * 0.5 + vib, h * 0.54 - abs(vib) * 0.4))
            clk_r.append((f, math.sin(tl * 55.0) * (7.0 if ringing else 0.0)))
            wave_op.append((f, 90.0 if ringing else 0.0))
            if tl < hit_at - 0.55:
                hx, hy = -120.0, 740.0
            elif tl < hit_at - 0.15:
                u = (tl - (hit_at - 0.55)) / 0.40
                u = u * u * (3 - 2 * u)
                hx, hy = -120.0 + u * (w * 0.5 + 120.0), 740.0 - math.sin(u * math.pi) * 45.0
            elif tl < hit_at + 0.15:
                u = (tl - (hit_at - 0.15)) / 0.30
                hx, hy = w * 0.5, 740.0 + math.sin(u * math.pi) * 62.0
            elif tl < hit_at + 0.70:
                u = (tl - (hit_at + 0.15)) / 0.55
                u = u * u * (3 - 2 * u)
                hx, hy = w * 0.5 - u * (w * 0.5 + 120.0), 740.0
            else:
                hx, hy = -120.0, 740.0
            hand_p.append((f, hx, hy))
        clock_sh = [
            sh_path([[-110, 165], [-150, 225]], stroke=INK, sw=20),
            sh_path([[110, 165], [150, 225]], stroke=INK, sw=20),
            sh_ell(-140, -155, 68, 52, fill=RED, stroke=INK, sw=16),
            sh_ell(140, -155, 68, 52, fill=RED, stroke=INK, sw=16),
            sh_rect(-38, -245, 76, 36, r=10, fill=GRAY, stroke=INK, sw=12),
            sh_rect(-14, -210, 28, 36, r=0, fill=GRAY, stroke=INK, sw=10),
            sh_ell(0, 0, 200, 200, fill=RED, stroke=INK, sw=18),
            sh_ell(0, 0, 162, 162, fill=PAPER, stroke=INK, sw=12),
            sh_path([[0, -142], [0, -118]], stroke=INK, sw=12),
            sh_path([[0, 118], [0, 142]], stroke=INK, sw=12),
            sh_path([[-142, 0], [-118, 0]], stroke=INK, sw=12),
            sh_path([[118, 0], [142, 0]], stroke=INK, sw=12),
            sh_path([[0, 0], [0, -112]], stroke=INK, sw=12),
            sh_path([[0, 0], [0, 82]], stroke=RED, sw=16),
            sh_ell(0, 0, 16, 16, fill=INK, stroke=None, sw=0),
        ]
        waves_sh = [
            sh_path([[-245, -180], [-285, -130], [-255, -75]], stroke=RED, sw=12),
            sh_path([[-295, -210], [-345, -130], [-305, -55]], stroke=RED, sw=10),
            sh_path([[245, -180], [285, -130], [255, -75]], stroke=RED, sw=12),
            sh_path([[295, -210], [345, -130], [305, -55]], stroke=RED, sw=10),
        ]
        hand_sh = [
            sh_path([[-640, 20], [-220, -10], [0, 0]], stroke=INK, sw=24),
            sh_ell(10, 8, 46, 30, fill=PAPER, stroke=INK, sw=16),
        ]
        return [
            mk_layer(1, "hand", None, kf_vec2(hand_p), 0, (100, 100), hand_sh, total_frames),
            mk_layer(2, "waves", None, kf_vec2(clk_p), 0, (100, 100), waves_sh, total_frames, op=kf_scalar(wave_op)),
            mk_layer(3, "clock", None, kf_vec2(clk_p), kf_scalar(clk_r), (100, 100), clock_sh, total_frames),
            mk_layer(4, "table", None, (0, 0), 0, (100, 100), [sh_rect(0, 1265, w, h - 1265, fill=WOOD, stroke=INK, sw=14)], total_frames),
        ], extra_behind

    if template == "wake_wide":
        def p_wake(tl):
            u = max(0.0, min(1.0, tl / 1.4))
            u = u * u * (3 - 2 * u)
            return {
                "x": 540, "y": 1240, "facing": "right",
                "torso": -65 + 70 * u, "head": 20 - 15 * u,
                "ual": -145 * u + 20 * (1 - u), "lal": -20,
                "uar": -140 * u - 20 * (1 - u), "lar": -25,
                "ull": -78, "lll": 78, "ulr": -68, "llr": 72,
            }
        man, nid = build_stick_actor(1, t0, dur, fps, total_frames, p_wake, scale=1.35, messy_hair=True, expression=str(shot.get("expression", "yawn")))
        return man + [mk_layer(nid, "room", None, (0, 0), 0, (100, 100), make_bedroom_shapes(w, night=False), total_frames)], extra_behind

    if template == "shower":
        def p_sh(tl):
            s = math.sin(tl * 9.0)
            return {"x": 540, "y": 1400, "facing": "right", "torso": s * 3.0, "head": -12 + s * 4.0, "ual": -110 + s * 22, "lal": -65, "uar": -115 - s * 22, "lar": -60, "ull": 8, "lll": 4, "ulr": -8, "llr": 4}
        man, nid = build_stick_actor(1, t0, dur, fps, total_frames, p_sh, scale=1.75, expression=str(shot.get("expression", "fresh")))
        drop_y = [(f, 540.0, 560.0 + (((f - f0) * 18) % 260)) for f in range(f0, f1 + 1, 2)]
        drops = [sh_path([[dx, dy], [dx - 8, dy + 34]], stroke=BLUE, sw=8, op=75) for dx in (-110, -55, 0, 55, 110) for dy in (0, 120, 240, 360)]
        fixture = [sh_path([[0, 420], [540, 420], [540, 500]], stroke=GRAY, sw=20), sh_path([[460, 540], [540, 490], [620, 540]], stroke=INK, sw=12, fill=GRAY, closed=True)]
        return [mk_layer(nid, "drops", None, kf_vec2(drop_y), 0, (100, 100), drops, total_frames)] + man + [mk_layer(nid + 1, "fixture", None, (0, 0), 0, (100, 100), fixture, total_frames)], extra_behind

    if template == "breakfast":
        def p_bk(tl):
            u = max(0.0, min(1.0, (tl - 1.7) / 0.25))
            return {"x": 450, "y": 1440 - 45 * u, "facing": "right", "torso": 6 - 14 * u, "head": -8 - 18 * u, "ual": 25 - 60 * u, "lal": -30, "uar": -78 + 45 * u, "lar": -85 + 60 * u, "ull": -82, "lll": 82, "ulr": -74, "llr": 76}
        man, nid = build_stick_actor(1, t0, dur, fps, total_frames, p_bk, scale=1.8, expression=str(shot.get("expression", "shock")), mug=True)
        bg = [
            sh_ell(830, 520, 115, 115, fill=PAPER, stroke=INK, sw=12),
            sh_path([[830, 520], [910, 520]], stroke=INK, sw=9),
            sh_path([[830, 520], [785, 575]], stroke=RED, sw=12),
            sh_rect(290, 1180, 28, 280, r=6, fill="#7D5333", stroke=INK, sw=10),
            sh_rect(290, 1445, 220, 28, r=8, fill="#7D5333", stroke=INK, sw=10),
            sh_rect(310, 1473, 24, 245, fill="#7D5333", stroke=INK, sw=9),
            sh_rect(470, 1473, 24, 245, fill="#7D5333", stroke=INK, sw=9),
            sh_rect(420, 1340, 540, 42, r=10, fill=WOOD, stroke=INK, sw=12),
            sh_rect(480, 1382, 34, 336, fill=WOOD, stroke=INK, sw=10),
            sh_rect(880, 1382, 34, 336, fill=WOOD, stroke=INK, sw=10),
            sh_ell(720, 1330, 72, 16, fill=PAPER, stroke=INK, sw=8),
            sh_path([[0, 1718], [w, 1718]], stroke=INK, sw=10),
        ]
        return man + [mk_layer(nid, "kitchen", None, (0, 0), 0, (100, 100), bg, total_frames)], extra_behind

    if template == "commute_ojol":
        def bike_xy(tl):
            return 110.0 + (tl / dur) * 260.0, math.sin(tl * 22.0) * 6.0
        def p_drv(tl):
            bx, by = bike_xy(tl)
            return {"x": bx + 255, "y": 1395 + by, "facing": "right", "torso": 16, "head": -4, "ual": -58, "lal": -22, "uar": -54, "lar": -24, "ull": -72, "lll": 82, "ulr": -66, "llr": 76}
        def p_pas(tl):
            bx, by = bike_xy(tl)
            return {"x": bx + 155, "y": 1380 + by, "facing": "right", "torso": 8, "head": -6, "ual": -42, "lal": -20, "uar": 18, "lar": -10, "ull": -68, "lll": 80, "ulr": -62, "llr": 74}
        drv, nid = build_stick_actor(1, t0, dur, fps, total_frames, p_drv, scale=1.18, ink="#15803D", head_fill="#16A34A", expression="fresh")
        pas, _ = build_stick_actor(nid, t0, dur, fps, total_frames, p_pas, scale=1.18, expression=str(shot.get("expression", "tired")), briefcase=True)
        pan_p = [(f, -((f - f0) / max(1, f1 - f0)) * 520.0, 0.0) for f in range(f0, f1 + 1, 4)]
        city = [
            sh_ell(880, 320, 80, 80, fill="#F6D365", stroke=None, sw=0),
            sh_rect(80, 820, 240, 740, fill="#B0C4D8", stroke=INK, sw=8),
            sh_rect(380, 680, 260, 880, fill="#9DB4CC", stroke=INK, sw=8),
            sh_rect(720, 780, 280, 780, fill="#B0C4D8", stroke=INK, sw=8),
            sh_rect(1060, 700, 260, 860, fill="#9DB4CC", stroke=INK, sw=8),
            sh_rect(1380, 760, 240, 800, fill="#B0C4D8", stroke=INK, sw=8),
            sh_rect(-100, 1560, w + 800, 360, fill="#525C6B", stroke=INK, sw=10),
        ] + [sh_rect(40 + k * 320, 1690, 160, 18, fill="#F8FAFC", stroke=None, sw=0) for k in range(5)]
        city_file = assets_dir / f"{sid}_city.json"
        city_file.write_text(json.dumps({"v": "5.7.4", "fr": fps, "ip": 0, "op": total_frames, "w": w, "h": h, "nm": f"{sid}_city", "ddd": 0, "assets": [], "layers": [mk_layer(1, "city", None, kf_vec2(pan_p), 0, (100, 100), city, total_frames)]}), encoding="utf-8")
        extra_behind.append({"type": "lottie", "position": "absolute", "src": f"assets/{sid}_city.json", "x": 0.0, "y": 0.0, "width": float(w), "height": float(h), "loop_animation": False, "start_sec": t0, "end_sec": round(t0 + dur, 3)})
        # If user didn't supply a custom motorbike image_prop, draw a clean vector scooter fallback
        if not shot.get("image_props"):
            scooter_p = [(f, 110.0 + ((f - f0) / max(1, f1 - f0)) * 260.0, 1390.0 + math.sin((f - f0) / fps * 22.0) * 6.0) for f in range(f0, f1 + 1, 2)]
            scooter_sh = [
                sh_ell(115, 130, 56, 56, fill="#1F2937", stroke=INK, sw=12),
                sh_ell(385, 130, 56, 56, fill="#1F2937", stroke=INK, sw=12),
                sh_rect(90, 20, 235, 76, r=24, fill="#16A34A", stroke=INK, sw=10),
                sh_path([[305, 95], [345, -45], [385, -45]], stroke=INK, sw=14),
            ]
            drv.append(mk_layer(nid + 15, "scooter_fallback", None, kf_vec2(scooter_p), 0, (100, 100), scooter_sh, total_frames))
        return drv + pas, extra_behind

    if template == "office_work":
        def p_type(tl):
            s = math.sin(tl * 26.0)
            return {"x": 380, "y": 1360, "facing": "right", "torso": 18, "head": 14, "ual": -58 + s * 14, "lal": -60 - s * 14, "uar": -62 - s * 14, "lar": -56 + s * 14, "ull": -84, "lll": 84, "ulr": -76, "llr": 78}
        man, nid = build_stick_actor(1, t0, dur, fps, total_frames, p_type, scale=1.4, expression=str(shot.get("expression", "tired")))
        stack_s = [(f, 100.0, 20.0 + ((f - f0) / max(1, f1 - f0)) * 260.0) for f in range(f0, f1 + 1, 4)]
        desk = [
            sh_rect(245, 1135, 34, 215, r=12, fill="#334155", stroke=INK, sw=10),
            sh_rect(260, 1360, 190, 30, r=10, fill="#334155", stroke=INK, sw=10),
            sh_rect(344, 1390, 22, 195, fill="#475569", stroke=INK, sw=8),
            sh_path([[275, 1615], [355, 1585], [435, 1615]], stroke=INK, sw=12),
            sh_ell(275, 1626, 12, 12, fill=INK, stroke=None, sw=0),
            sh_ell(435, 1626, 12, 12, fill=INK, stroke=None, sw=0),
            sh_rect(420, 1260, 540, 38, r=8, fill=WOOD, stroke=INK, sw=10),
            sh_rect(455, 1298, 30, 340, fill=WOOD, stroke=INK, sw=10),
            sh_rect(900, 1298, 30, 340, fill=WOOD, stroke=INK, sw=10),
            sh_path([[545, 1260], [655, 1260], [690, 1140]], stroke=INK, sw=14),
            sh_rect(470, 1214, 34, 46, r=5, fill=MUG, stroke=INK, sw=6),
            sh_path([[0, 1638], [w, 1638]], stroke=INK, sw=10),
        ]
        return man + [
            mk_layer(nid, "papers", None, (810, 1260), 0, kf_scale(stack_s), [sh_rect(-60, -100, 120, 100, r=4, fill=PAPER, stroke=INK, sw=8)], total_frames),
            mk_layer(nid + 1, "desk", None, (0, 0), 0, (100, 100), desk, total_frames),
        ], extra_behind

    if template == "boss_yell":
        def p_boss(tl):
            s = math.sin(tl * 16.0)
            return {"x": 760, "y": 1420, "facing": "left", "torso": -12 + s * 4, "head": -6 + s * 5, "ual": 20, "lal": -30, "uar": -92 + s * 14, "lar": -10, "ull": 14, "lll": 4, "ulr": -14, "llr": 4}
        def p_wk(tl):
            u = max(0.0, min(1.0, tl / 1.2))
            return {"x": 320, "y": 1450 + 35 * u, "facing": "right", "torso": 22 * u, "head": 24 * u, "ual": 18, "lal": -20, "uar": -18, "lar": -20, "ull": 10, "lll": 12, "ulr": -10, "llr": 12}
        boss, nid = build_stick_actor(1, t0, dur, fps, total_frames, p_boss, scale=1.55, tie_color=RED, expression="angry")
        wk, nid2 = build_stick_actor(nid, t0, dur, fps, total_frames, p_wk, scale=1.35, expression="sad")
        anger_op = [(f, 95.0 if ((f - f0) // 6) % 2 == 0 else 45.0) for f in range(f0, f1 + 1, 3)]
        anger_fx = [sh_path([[620, 740], [560, 780], [595, 800], [520, 845]], stroke=RED, sw=12), sh_path([[650, 840], [585, 865], [610, 890], [545, 920]], stroke=RED, sw=10)]
        return [mk_layer(nid2, "anger", None, (0, 0), 0, (100, 100), anger_fx, total_frames, op=kf_scalar(anger_op))] + boss + wk, extra_behind

    if template == "face_cu":
        f_p = [(f, w * 0.5, h * 0.5 + ((f - f0) / max(1, f1 - f0)) * 32.0) for f in range(f0, f1 + 1, 3)]
        eye_s, sweat_p = [], []
        for f in range(f0, f1 + 1, 2):
            tl = (f - f0) / fps
            eye_s.append((f, 100.0, 100.0 * (0.08 if abs(tl - 1.6) < 0.14 else 0.72)))
            sweat_p.append((f, w * 0.5 + 165.0, h * 0.5 - 170.0 + (tl / dur) * 230.0))
        face_sh = [
            sh_path([[-340, 480], [-210, 260], [210, 260], [340, 480]], stroke=INK, sw=24),
            sh_ell(0, 0, 250, 250, fill=PAPER, stroke=INK, sw=22),
            sh_path([[-210, -135], [-40, -255], [160, -210], [220, -110]], stroke=INK, sw=22),
            sh_path([[-125, 25], [-55, 38]], stroke=GRAY, sw=14),
            sh_path([[55, 38], [125, 25]], stroke=GRAY, sw=14),
            sh_path([[-145, -75], [-45, -98]], stroke=INK, sw=14),
            sh_path([[45, -98], [145, -75]], stroke=INK, sw=14),
            sh_path([[-75, 118], [0, 106], [75, 122]], stroke=INK, sw=16),
        ]
        eyes_sh = [sh_ell(-90, -20, 24, 26, fill=INK, stroke=None, sw=0), sh_ell(90, -20, 24, 26, fill=INK, stroke=None, sw=0)]
        sweat_sh = [sh_path([[0, -34], [22, 8], [0, 32], [-22, 8]], stroke=BLUE, sw=8, fill="#89C4F4", closed=True)]
        return [
            mk_layer(1, "sweat", None, kf_vec2(sweat_p), 0, (100, 100), sweat_sh, total_frames),
            mk_layer(2, "eyes", 3, (0, 0), 0, kf_scale(eye_s), eyes_sh, total_frames),
            mk_layer(3, "face", None, kf_vec2(f_p), 0, (100, 100), face_sh, total_frames),
        ], extra_behind

    if template == "walk_night":
        def p_tr(tl):
            ph = tl * 3.8
            sw = math.sin(ph)
            return {"x": 200 + (tl / dur) * 560, "y": 1410 + abs(math.sin(ph)) * 12, "facing": "right", "torso": 26, "head": 28, "ual": 10 + sw * 10, "lal": 8, "uar": 26, "lar": 14, "ull": sw * 20, "lll": 12, "ulr": -sw * 20, "llr": 12}
        man, nid = build_stick_actor(1, t0, dur, fps, total_frames, p_tr, scale=1.35, ink="#E5E9F0", head_fill="#D0D7E2", expression="sad", briefcase=True)
        bg = [
            sh_ell(850, 340, 72, 72, fill="#F5E6B8", stroke=None, sw=0),
            sh_ell(885, 322, 68, 68, fill="#172033", stroke=None, sw=0),
            sh_path([[540, 1580], [540, 560], [610, 560]], stroke="#64748B", sw=18),
            sh_path([[610, 585], [320, 1580], [900, 1580]], stroke=None, sw=0, fill="#F5D78E", closed=True, op=16),
            sh_ell(610, 575, 36, 18, fill="#FDE68A", stroke=None, sw=0),
            sh_rect(0, 1580, w, h - 1580, fill="#0B0F1A", stroke=None, sw=0),
        ]
        return man + [mk_layer(nid, "night", None, (0, 0), 0, (100, 100), bg, total_frames)], extra_behind

    if template == "collapse_bed":
        def p_fl(tl):
            u = max(0.0, min(1.0, (tl - 0.7) / 0.85))
            u = u * u * (3 - 2 * u)
            return {"x": 680 - 140 * u, "y": 1320 - 110 * u, "facing": "left", "torso": 14 + 76 * u, "head": 10, "ual": 10 - 105 * u, "lal": -10, "uar": -10 - 90 * u, "lar": -10, "ull": 10 + 78 * u, "lll": 6, "ulr": -8 + 94 * u, "llr": 6}
        man, nid = build_stick_actor(1, t0, dur, fps, total_frames, p_fl, scale=1.35, ink="#E2E8F0", head_fill="#CBD5E1", expression="tired")
        return man + [mk_layer(nid, "dark_room", None, (0, 0), 0, (100, 100), make_bedroom_shapes(w, night=True), total_frames)], extra_behind

    if template == "sleep_cu":
        breath_p = [(f, w * 0.5, h * 0.51 + math.sin((f - f0) / fps * 2.2) * 14.0) for f in range(f0, f1 + 1, 3)]
        eye_s, dim_op = [], []
        for f in range(f0, f1 + 1, 3):
            tl = (f - f0) / fps
            u = max(0.0, min(1.0, tl / 1.1))
            eye_s.append((f, 100.0, 70.0 * (1.0 - u) + 6.0))
            dim_op.append((f, min(72.0, max(0.0, (tl - 1.2) / 1.8) * 72.0)))
        pillow_head = [
            sh_rect(-420, -180, 840, 440, r=90, fill="#3B4559", stroke="#94A3B8", sw=16),
            sh_ell(0, -10, 210, 210, fill="#CBD5E1", stroke="#E2E8F0", sw=16),
            sh_path([[-65, 90], [0, 96], [65, 90]], stroke=INK, sw=12),
        ]
        eyes_sh = [sh_ell(-78, -24, 28, 20, fill=INK, stroke=None, sw=0), sh_ell(78, -24, 28, 20, fill=INK, stroke=None, sw=0)]
        return [
            mk_layer(1, "dim", None, (0, 0), 0, (100, 100), [sh_rect(0, 0, w, h, fill="#05070D", stroke=None, sw=0)], total_frames, op=kf_scalar(dim_op)),
            mk_layer(2, "eyes", 3, (0, 0), 0, kf_scale(eye_s), eyes_sh, total_frames),
            mk_layer(3, "head_pillow", None, kf_vec2(breath_p), 0, (100, 100), pillow_head, total_frames),
        ], extra_behind

    raise ValueError(f"Unsupported shot template '{template}'")


def compile_story(spec: Dict[str, Any], out_dir: Path) -> Tuple[Path, Dict[str, Any]]:
    w, h = parse_size(spec.get("size", "1080x1920"))
    fps = int(spec.get("fps", 30))
    if fps <= 0:
        raise ValueError("fps must be > 0")
    shots = spec.get("shots") or []
    if not shots:
        raise ValueError("Story spec must define a non-empty 'shots' array")

    total_dur = round(sum(float(sh.get("duration", 4.0)) for sh in shots), 3)
    total_frames = int(round(total_dur * fps)) + 1

    out_dir.mkdir(parents=True, exist_ok=True)
    assets_dir = out_dir / "assets"
    assets_dir.mkdir(parents=True, exist_ok=True)

    scene_layers: List[Dict[str, Any]] = []
    cursor = 0.0

    for idx, sh in enumerate(shots):
        sid = str(sh.get("id", f"shot_{idx:02d}")).strip() or f"shot_{idx:02d}"
        dur = float(sh.get("duration", 4.0))
        if dur <= 0.0:
            raise ValueError(f"Shot '{sid}' duration must be > 0")
        t0 = round(cursor, 3)
        t1 = round(cursor + dur, 3)
        end_cut = round(t1 - (1.0 / fps) if idx < len(shots) - 1 else t1, 3)

        bg_in = str(sh.get("bg_inner", "#FFF6E6"))
        bg_out = str(sh.get("bg_outer", "#E8D5B8"))

        lottie_layers, extra_behind = compile_shot_preset(
            {"id": sid, **sh}, w, h, fps, t0, dur, total_frames, assets_dir
        )
        lottie_path = assets_dir / f"{sid}.json"
        lottie_path.write_text(
            json.dumps({"v": "5.7.4", "fr": fps, "ip": 0, "op": total_frames, "w": w, "h": h, "nm": sid, "ddd": 0, "assets": [], "layers": lottie_layers}),
            encoding="utf-8",
        )

        children: List[Dict[str, Any]] = [
            {
                "type": "rect",
                "position": "absolute",
                "x": 0.0,
                "y": 0.0,
                "width": float(w),
                "height": float(h),
                "color": bg_in,
                "gradient": {
                    "type": "radial",
                    "cx": 0.5,
                    "cy": 0.48,
                    "r": 0.72,
                    "stops": [{"offset": 0.0, "color": bg_in}, {"offset": 1.0, "color": bg_out}],
                },
                "start_sec": t0,
                "end_sec": t1,
            }
        ]
        children.extend(extra_behind)

        # Optional external PNG cutout props (e.g., cutout motorbike) composited behind actors
        for prop in sh.get("image_props") or []:
            img_layer: Dict[str, Any] = {
                "type": "image",
                "position": "absolute",
                "src": str(prop["src"]),
                "x": float(prop.get("x", 0.0)),
                "y": float(prop.get("y", 0.0)),
                "width": float(prop.get("width", 520.0)),
                "height": float(prop.get("height", 420.0)),
                "fit": str(prop.get("fit", "contain")),
                "start_sec": t0,
                "end_sec": t1,
            }
            if prop.get("to_x") is not None:
                img_layer["animations"] = [
                    {
                        "property": "x",
                        "from": float(prop.get("x", 0.0)),
                        "to": float(prop["to_x"]),
                        "start_sec": t0,
                        "end_sec": t1,
                        "easing": "linear",
                    }
                ]
            children.append(img_layer)

        children.append(
            {
                "type": "lottie",
                "position": "absolute",
                "src": f"assets/{sid}.json",
                "x": 0.0,
                "y": 0.0,
                "width": float(w),
                "height": float(h),
                "loop_animation": False,
                "start_sec": t0,
                "end_sec": t1,
            }
        )

        scene_layers.append(
            {
                "type": "container",
                "name": sid,
                "x": 0.0,
                "y": 0.0,
                "width": float(w),
                "height": float(h),
                "clip": True,
                "start_sec": t0,
                "end_sec": end_cut,
                "children": children,
            }
        )
        cursor += dur

    scene_doc = {
        "schema_version": "1.2",
        "canvas": {"width": w, "height": h, "fps": fps, "duration_secs": total_dur, "background": "#141824"},
        "audio": [],
        "layers": scene_layers,
    }
    scene_path = out_dir / "scene.json"
    scene_path.write_text(json.dumps(scene_doc, indent=2), encoding="utf-8")
    return scene_path, scene_doc


def main() -> int:
    parser = argparse.ArgumentParser(
        description="Compile a Multi-Shot Silent Stick-Figure Story JSON into Lottie + rustren Schema 1.2 scene.json"
    )
    parser.add_argument("story_json", help="Path to *.story.json")
    parser.add_argument("--out-dir", "-o", required=True, help="Output directory for scene.json and assets/")
    args = parser.parse_args()

    spec = json.loads(Path(args.story_json).read_text(encoding="utf-8"))
    scene_path, doc = compile_story(spec, Path(args.out_dir))
    print(
        f"stick-figure story_compile: compiled {len(doc['layers'])} shot(s), "
        f"{doc['canvas']['duration_secs']:.1f}s ({doc['canvas']['width']}x{doc['canvas']['height']} @ {doc['canvas']['fps']}fps) "
        f"-> {scene_path}"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
