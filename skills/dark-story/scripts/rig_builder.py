#!/usr/bin/env python3
"""Dark-Story Modular Wayang Rig & 6-Plane Kelir Act Compiler for rustren (Schema 1.2).

Zero external dependencies (Python 3.9+ stdlib only — Termux & VPS ready).

Grounded in empirical visual & numeric measurements from Mitos Sandekala, story Rawi,
and Kelir Malam (`references/style_metrics.json`):
  1. Organic Bezier cut-out puppet rigs (`torso -> head`, `shoulder -> elbow -> hand`,
     `hip -> knee -> foot`) compiled to Pure Bodymovin Lottie JSON using cubic Bezier
     tangent curves (never blocky 4-point trapezoids) and native stepped hold keyframes
     (`h: 1`, `step_frames` 3..6 for 2-9fps puppet cadence).
     - Supports full-body diorama rigs AND close-up profile silhouette busts (`bust_profile`).
     - Supports `silhouette` (Kelir Malam / story Rawi) and `flat_cutout` (Mitos Sandekala)
       styles, custom headwear (`konde`, `peci`, `hood`, `none`), rim-light, focal highlights,
       and arbitrary custom silhouette/prop polygons.
     - Offsets Lottie keyframes by global shot start frame (`s_start * fps`) so multi-shot
       Acts trigger poses at their exact timeline timestamps in rustren.
  2. 6-Plane Kelir diorama scaffolding in editable rustren Schema 1.2 `scene.json`
     (Layer 0 radial blencong halo with valid `stops`, Layer 1 distant blur, Layer 2
     midground, Layer 3 hero Lottie rig, Layer 4 practical glow `blend_mode: "screen"`,
     Layer 5 foreground framing blur + vignette).
  3. Bespoke inline SVG sets/props are auto-ensured to carry `xmlns` + camelCase `viewBox`
     and exported to external `.svg` files under `assets/` (0 `static_monolithic_svg` /
     `SVG_MISSING_VIEWBOX` warnings).
  4. Audio tracks automatically clamp `trim_end_sec <= canvas.duration_secs`.
"""

from __future__ import annotations

import argparse
import json
import math
import re
from pathlib import Path
from typing import Any, Dict, List, Optional, Tuple

PALETTES: Dict[str, Dict[str, str]] = {
    "amber": {
        "bg": "#130904",
        "silhouette": "#130904",
        "silhouette_alt": "#1E120C",
        "midground": "#442813",
        "midground_warm": "#6D4724",
        "halo_inner": "#CF9B59",
        "halo_mid": "#9A6B38",
        "halo_outer": "#130904",
        "highlight": "#D8CCB8",
        "accent": "#C87533",
        "rim": "#DFB47A",
        "skin": "#C99A72",
    },
    "twilight": {
        "bg": "#161917",
        "silhouette": "#161917",
        "silhouette_alt": "#222623",
        "midground": "#3E372E",
        "midground_warm": "#615C4B",
        "halo_inner": "#B8BCB1",
        "halo_mid": "#7F908E",
        "halo_outer": "#161917",
        "highlight": "#D8CCB8",
        "accent": "#AF8945",
        "rim": "#B8BCB1",
        "skin": "#C4A084",
    },
}

DEFAULT_POSE: Dict[str, float] = {
    "torso": 0.0,
    "head": 0.0,
    "upper_arm_l": 16.0,
    "lower_arm_l": -14.0,
    "upper_arm_r": -16.0,
    "lower_arm_r": -18.0,
    "upper_leg_l": 8.0,
    "lower_leg_l": 4.0,
    "upper_leg_r": -8.0,
    "lower_leg_r": 6.0,
    "bob_y": 0.0,
}

BONE_KEYS = (
    "torso",
    "head",
    "upper_arm_l",
    "lower_arm_l",
    "upper_arm_r",
    "lower_arm_r",
    "upper_leg_l",
    "lower_leg_l",
    "upper_leg_r",
    "lower_leg_r",
)


def clamp(v: float, lo: float, hi: float) -> float:
    return max(lo, min(hi, v))


def hex_to_rgba(hex_str: str, alpha: float = 1.0) -> List[float]:
    s = str(hex_str).strip().lstrip("#")
    if len(s) == 3:
        s = "".join(c * 2 for c in s)
    if len(s) not in (6, 8):
        raise ValueError(f"Invalid hex color: {hex_str!r}")
    r = int(s[0:2], 16) / 255.0
    g = int(s[2:4], 16) / 255.0
    b = int(s[4:6], 16) / 255.0
    a = (int(s[6:8], 16) / 255.0) * alpha if len(s) == 8 else alpha
    return [round(r, 4), round(g, 4), round(b, 4), round(clamp(a, 0.0, 1.0), 4)]


def snap_global_frame(
    shot_start_sec: float,
    local_sec: float,
    fps: int,
    step_frames: int,
    max_frame: int,
) -> int:
    """Snap local shot time to step_frames grid and offset by shot_start_sec for global Lottie time."""
    local_raw = int(round(local_sec * fps))
    if step_frames > 1:
        local_raw = int(round(local_raw / step_frames) * step_frames)
    global_frame = int(round(shot_start_sec * fps)) + local_raw
    return int(clamp(global_frame, 0, max_frame))


def build_stepped_scalar_prop(samples: List[Tuple[int, float]], stepped: bool = False) -> Dict[str, Any]:
    """Build a Bodymovin scalar property (smooth 30fps by default; optional h:1 stepped)."""
    by_frame: Dict[int, float] = {}
    for f, v in samples:
        by_frame[int(f)] = round(float(v), 3)
    ordered = sorted(by_frame.items())
    if not ordered:
        return {"a": 0, "k": 0.0}
    if len(ordered) == 1 or all(abs(v - ordered[0][1]) < 1e-4 for _, v in ordered):
        return {"a": 0, "k": ordered[0][1]}
    kfs: List[Dict[str, Any]] = []
    for idx, (f, v) in enumerate(ordered):
        kf: Dict[str, Any] = {"t": f, "s": [v]}
        if idx < len(ordered) - 1:
            if stepped:
                kf["h"] = 1
            else:
                kf["e"] = [ordered[idx + 1][1]]
                kf["i"] = {"x": [0.667], "y": [1.0]}
                kf["o"] = {"x": [0.333], "y": [0.0]}
        kfs.append(kf)
    return {"a": 1, "k": kfs}


def build_stepped_vec2_prop(samples: List[Tuple[int, float, float]], stepped: bool = False) -> Dict[str, Any]:
    """Build a Bodymovin 2D/3D vector property (smooth 30fps by default; optional h:1 stepped)."""
    by_frame: Dict[int, Tuple[float, float]] = {}
    for f, x, y in samples:
        by_frame[int(f)] = (round(float(x), 2), round(float(y), 2))
    ordered = sorted(by_frame.items())
    if not ordered:
        return {"a": 0, "k": [0.0, 0.0, 0.0]}
    first = ordered[0][1]
    if len(ordered) == 1 or all(
        abs(p[0] - first[0]) < 1e-3 and abs(p[1] - first[1]) < 1e-3 for _, p in ordered
    ):
        return {"a": 0, "k": [first[0], first[1], 0.0]}
    kfs: List[Dict[str, Any]] = []
    for idx, (f, (x, y)) in enumerate(ordered):
        kf: Dict[str, Any] = {"t": f, "s": [x, y, 0.0]}
        if idx < len(ordered) - 1:
            if stepped:
                kf["h"] = 1
            else:
                nx, ny = ordered[idx + 1][1]
                kf["e"] = [nx, ny, 0.0]
                kf["i"] = {"x": 0.667, "y": 1.0}
                kf["o"] = {"x": 0.333, "y": 0.0}
        kfs.append(kf)
    return {"a": 1, "k": kfs}


def make_bezier_shape(
    vertices: List[List[float]],
    in_tangents: Optional[List[List[float]]] = None,
    out_tangents: Optional[List[List[float]]] = None,
    fill_hex: Optional[str] = None,
    rim_hex: Optional[str] = None,
    rim_width: float = 0.0,
    rim_opacity: float = 75.0,
    opacity: float = 100.0,
    closed: bool = True,
    name: str = "shape",
) -> Dict[str, Any]:
    """Create a Lottie shape group with smooth cubic Bezier tangents."""
    n = len(vertices)
    ins = in_tangents if in_tangents is not None else [[0.0, 0.0] for _ in range(n)]
    outs = out_tangents if out_tangents is not None else [[0.0, 0.0] for _ in range(n)]
    items: List[Dict[str, Any]] = [
        {
            "ty": "sh",
            "d": 1,
            "ks": {
                "a": 0,
                "k": {"c": closed, "v": vertices, "i": ins, "o": outs},
            },
        }
    ]
    if fill_hex is not None:
        items.append(
            {
                "ty": "fl",
                "c": {"a": 0, "k": hex_to_rgba(fill_hex)},
                "o": {"a": 0, "k": opacity},
                "r": 1,
            }
        )
    if rim_hex and rim_width > 0.0:
        items.append(
            {
                "ty": "st",
                "c": {"a": 0, "k": hex_to_rgba(rim_hex)},
                "o": {"a": 0, "k": rim_opacity},
                "w": {"a": 0, "k": round(float(rim_width), 2)},
                "lc": 2,
                "lj": 2,
            }
        )
    items.append(
        {
            "ty": "tr",
            "p": {"a": 0, "k": [0.0, 0.0]},
            "a": {"a": 0, "k": [0.0, 0.0]},
            "s": {"a": 0, "k": [100.0, 100.0]},
            "r": {"a": 0, "k": 0.0},
            "o": {"a": 0, "k": 100.0},
        }
    )
    return {"ty": "gr", "nm": name, "it": items}


def scale_pts(pts: List[Tuple[float, float]], s: float) -> List[List[float]]:
    return [[round(x * s, 2), round(y * s, 2)] for x, y in pts]


def organic_capsule_bezier(
    length: float,
    top_r: float,
    bot_r: float,
    bulge: float = 1.06,
) -> Tuple[List[List[float]], List[List[float]], List[List[float]]]:
    """Smooth rounded organic limb capsule anchored at joint (0, 0) extending to (0, length)."""
    k = 0.552
    mid_y = length * 0.48
    mid_r = ((top_r + bot_r) * 0.5) * bulge
    v = [
        [0.0, -top_r],
        [top_r, 0.0],
        [mid_r, mid_y],
        [bot_r, length],
        [0.0, length + bot_r],
        [-bot_r, length],
        [-mid_r, mid_y],
        [-top_r, 0.0],
    ]
    i_t = [
        [-top_r * k, 0.0],
        [0.0, -top_r * k],
        [0.0, -length * 0.16],
        [0.0, -length * 0.16],
        [bot_r * k, 0.0],
        [0.0, bot_r * k],
        [0.0, length * 0.16],
        [0.0, length * 0.16],
    ]
    o_t = [
        [top_r * k, 0.0],
        [0.0, length * 0.16],
        [0.0, length * 0.16],
        [0.0, bot_r * k],
        [-bot_r * k, 0.0],
        [0.0, -length * 0.16],
        [0.0, -length * 0.16],
        [0.0, -top_r * k],
    ]
    return (
        [[round(x, 2), round(y, 2)] for x, y in v],
        [[round(x, 2), round(y, 2)] for x, y in i_t],
        [[round(x, 2), round(y, 2)] for x, y in o_t],
    )


def organic_profile_head_bezier(
    s: float,
    headwear: str = "none",
) -> Tuple[List[List[float]], List[List[float]], List[List[float]]]:
    """Organic side-profile human head + neck (facing +X), modeled on story Rawi & Kelir Malam.

    Origin (0, 0) is at the base of the neck / collar so head rotation pivots naturally.
    """
    if headwear == "hood":
        # Kelir Malam hooded silhouette profile
        v = [
            (-16, 6),     # back neck base
            (-26, -16),   # hood back lower
            (-28, -46),   # hood back crown
            (-8, -66),    # hood top
            (18, -58),    # hood front brow overhang
            (16, -42),    # brow
            (23, -30),    # nose tip
            (17, -25),    # upper lip
            (18, -19),    # chin
            (10, -13),    # jaw under
            (12, 6),      # front neck/collar
        ]
        it = [
            (0, 6), (2, 10), (-2, 12), (-12, 2), (-8, -6),
            (2, -4), (-3, -4), (2, -2), (2, -2), (4, -2), (0, -6),
        ]
        ot = [
            (-6, -8), (-2, -12), (2, -14), (12, -2), (4, 6),
            (2, 4), (-2, 2), (1, 2), (-2, 3), (0, 6), (-8, 2),
        ]
        return scale_pts(v, s), scale_pts(it, s), scale_pts(ot, s)

    # Organic bare/hair human side-profile (story Rawi / Kelir Malam)
    v = [
        (-11, 6),     # back neck base
        (-13, -12),   # nape
        (-23, -34),   # occiput (back of skull)
        (-6, -58),    # crown top
        (14, -50),    # forehead
        (16, -38),    # brow bridge
        (23, -29),    # nose tip
        (16, -24),    # philtrum / upper lip
        (18, -20),    # lower lip
        (17, -14),    # chin
        (8, -11),     # submental / throat
        (10, 6),      # front neck base
    ]
    it = [
        (0, 5), (0, 6), (-3, 10), (-12, 2), (-7, -6),
        (-1, -4), (-2, -3), (2, -1), (1, -1), (2, -2), (4, -1), (0, -6),
    ]
    ot = [
        (-2, -6), (-4, -8), (-2, -14), (11, -2), (4, 4),
        (2, 3), (-1, 2), (2, 1), (0, 2), (-2, 3), (0, 5), (-7, 2),
    ]
    return scale_pts(v, s), scale_pts(it, s), scale_pts(ot, s)


def organic_front_head_bezier(
    s: float,
) -> Tuple[List[List[float]], List[List[float]], List[List[float]]]:
    """Symmetric organic front-facing human head + neck (origin (0,0) at neck base)."""
    v = [
        (-13, 8),     # left neck base
        (-12, -14),   # left neck upper
        (-21, -24),   # left jaw
        (-24, -42),   # left temple
        (0, -64),     # crown top
        (24, -42),    # right temple
        (21, -24),    # right jaw
        (12, -14),    # right neck upper
        (13, 8),      # right neck base
    ]
    it = [
        (0, 6), (0, 6), (-3, 7), (-3, 10),
        (-14, 0), (-3, -12), (3, -6), (2, -5), (0, -6),
    ]
    ot = [
        (0, -6), (-2, -5), (-3, -6), (3, -12),
        (14, 0), (3, 10), (3, 7), (0, 6), (-8, 2),
    ]
    return scale_pts(v, s), scale_pts(it, s), scale_pts(ot, s)


def make_eye_shape(cx: float, cy: float, rx: float, ry: float, color_hex: str, opacity: float = 85.0) -> Dict[str, Any]:
    """Subtle almond-shaped horror eye silhouette."""
    v = [
        [round(cx - rx, 2), round(cy, 2)],
        [round(cx, 2), round(cy - ry, 2)],
        [round(cx + rx, 2), round(cy, 2)],
        [round(cx, 2), round(cy + ry, 2)],
    ]
    it = [[-rx * 0.25, 0.0], [-rx * 0.45, 0.0], [rx * 0.25, 0.0], [rx * 0.45, 0.0]]
    ot = [[rx * 0.25, 0.0], [rx * 0.45, 0.0], [-rx * 0.25, 0.0], [-rx * 0.45, 0.0]]
    return make_bezier_shape(v, it, ot, fill_hex=color_hex, opacity=opacity, name="eye")


def organic_torso_bezier(
    torso_w: float,
    torso_h: float,
    bust_only: bool = False,
) -> Tuple[List[List[float]], List[List[float]], List[List[float]]]:
    """Curved organic human torso / shoulders (origin at hip (0,0), shoulders at y=-torso_h)."""
    hw_sh = torso_w * 0.56
    hw_chest = torso_w * 0.50
    hw_waist = torso_w * 0.37
    hw_hip = torso_w * 0.46

    if bust_only:
        # Broad draped shoulder-and-chest bust (story Rawi / Kelir Malam close-up)
        v = [
            [-hw_sh * 1.35, 22.0],
            [-hw_sh * 1.15, -torso_h * 0.52],
            [-hw_sh * 0.62, -torso_h * 0.96],
            [0.0, -torso_h * 1.02],
            [hw_sh * 0.58, -torso_h * 0.94],
            [hw_sh * 1.05, -torso_h * 0.48],
            [hw_sh * 1.25, 22.0],
        ]
        it = [
            [0.0, 12.0], [-4.0, 24.0], [-14.0, 10.0], [-16.0, 0.0],
            [-14.0, -4.0], [-8.0, -20.0], [-4.0, -22.0],
        ]
        ot = [
            [-4.0, -24.0], [6.0, -20.0], [12.0, -6.0], [16.0, 0.0],
            [14.0, 10.0], [6.0, 24.0], [-20.0, 0.0],
        ]
        return (
            [[round(x, 2), round(y, 2)] for x, y in v],
            [[round(x, 2), round(y, 2)] for x, y in it],
            [[round(x, 2), round(y, 2)] for x, y in ot],
        )

    v = [
        [-hw_hip, 6.0],
        [-hw_waist, -torso_h * 0.34],
        [-hw_chest, -torso_h * 0.72],
        [-hw_sh * 0.86, -torso_h * 0.94],
        [0.0, -torso_h * 1.02],
        [hw_sh * 0.88, -torso_h * 0.93],
        [hw_chest * 1.06, -torso_h * 0.68],
        [hw_waist * 0.96, -torso_h * 0.32],
        [hw_hip, 6.0],
    ]
    it = [
        [0.0, 4.0], [-2.0, 14.0], [-3.0, 14.0], [-8.0, 8.0],
        [-12.0, 0.0], [-10.0, -4.0], [-2.0, -12.0], [2.0, -12.0], [0.0, -12.0],
    ]
    ot = [
        [-3.0, -14.0], [-2.0, -14.0], [0.0, -12.0], [10.0, -6.0],
        [12.0, 0.0], [8.0, 8.0], [2.0, 14.0], [3.0, 14.0], [-14.0, 4.0],
    ]
    return (
        [[round(x, 2), round(y, 2)] for x, y in v],
        [[round(x, 2), round(y, 2)] for x, y in it],
        [[round(x, 2), round(y, 2)] for x, y in ot],
    )


def make_ell_group(cx: float, cy: float, rx: float, ry: float, fill_hex: str, opacity: float = 100.0, name: str = "el") -> Dict[str, Any]:
    return {
        "ty": "gr",
        "nm": name,
        "it": [
            {"ty": "el", "p": {"a": 0, "k": [round(cx, 2), round(cy, 2)]}, "s": {"a": 0, "k": [round(rx * 2.0, 2), round(ry * 2.0, 2)]}},
            {"ty": "fl", "c": {"a": 0, "k": hex_to_rgba(fill_hex)}, "o": {"a": 0, "k": opacity}, "r": 1},
            {"ty": "tr", "p": {"a": 0, "k": [0.0, 0.0]}, "a": {"a": 0, "k": [0.0, 0.0]}, "s": {"a": 0, "k": [100.0, 100.0]}, "r": {"a": 0, "k": 0.0}, "o": {"a": 0, "k": 100.0}},
        ],
    }


def build_human_front_closeup_layers(
    char_def: Dict[str, Any],
    placement: Dict[str, Any],
    palette: Dict[str, str],
    fps: int,
    step_frames: int,
    shot_start_sec: float,
    total_frames: int,
    start_ind: int,
) -> Tuple[List[Dict[str, Any]], int]:
    """Emit expressive, lineless dark-story human front close-up (`emotion`: calm|fear|angry|sad)."""
    cid = str(char_def["id"])
    emotion = str(placement.get("emotion", char_def.get("emotion", "calm"))).lower()
    if emotion not in ("calm", "fear", "angry", "sad"):
        emotion = "calm"
    scale = float(placement.get("scale", 2.2)) * 0.45
    cx = float(placement.get("x", 960.0))
    cy = float(placement.get("y", 580.0))
    shot_dur = max(0.5, float(placement.get("_shot_dur", 4.0)))
    stepped = step_frames > 1

    skin = str(char_def.get("skin_color", "#A87B5A"))
    skin_shade = str(char_def.get("skin_shade", "#6E4930"))
    hair = str(char_def.get("hair_color", "#1A100A"))
    shirt = str(char_def.get("shirt_color", palette["highlight"]))
    sclera = "#EDE5D8"
    pupil = "#160D08"
    mouth_col = "#3D2216"
    brow_col = "#1E120B"

    def sc(pts: List[List[float]]) -> List[List[float]]:
        return [[round(x * scale, 2), round(y * scale, 2)] for x, y in pts]

    head_p, head_r = [], []
    eye_s, pupil_p = [], []
    brow_l_p, brow_l_r, brow_r_p, brow_r_r = [], [], [], []
    mouth_s, tear_p, tear_o = [], [], []

    step_sec = max(1, step_frames) / max(1, fps) if stepped else (2.0 / max(1, fps))
    t_local = 0.0
    while t_local <= shot_dur + 1e-4:
        f = snap_global_frame(shot_start_sec, t_local, fps, step_frames if stepped else 1, max(0, total_frames - 1))
        if emotion == "calm":
            hx, hy = cx, cy + math.sin(t_local * 2.2) * 3.0 * scale
            hr = math.sin(t_local * 1.3) * 2.0
            blink = 1.0
            for bt in (1.2, 3.1):
                if abs(t_local - bt) < 0.09:
                    blink = 0.08 + 0.92 * (abs(t_local - bt) / 0.09)
            esx, esy = 100.0, 100.0 * blink
            px, py = math.sin(t_local * 1.4) * 5.5 * scale, 0.0
            bl_y, br_y, bl_r, br_r = -28.0 * scale, -28.0 * scale, -3.0, 3.0
            msx, msy = 100.0, 100.0
        elif emotion == "fear":
            u = clamp((t_local - 0.6) / 0.30, 0.0, 1.0)
            u = u * u * (3.0 - 2.0 * u)
            hx = cx + math.sin(t_local * 36.0) * 1.8 * scale * u
            hy = cy - 12.0 * scale * u + math.sin(t_local * 5.0) * 1.5 * scale * u
            hr = -3.5 * u + math.sin(t_local * 22.0) * 0.8 * u
            esx, esy = 100.0 + 18.0 * u, 100.0 + 38.0 * u
            px, py = math.sin(t_local * 28.0) * 1.5 * scale * u, -1.5 * scale * u
            bl_y, br_y = (-28.0 - 14.0 * u) * scale, (-28.0 - 14.0 * u) * scale
            bl_r, br_r = -16.0 * u, 16.0 * u
            msx, msy = 100.0 - 10.0 * u, 100.0 + 160.0 * u
        elif emotion == "angry":
            u = clamp((t_local - 0.5) / 0.45, 0.0, 1.0)
            u = u * u * (3.0 - 2.0 * u)
            hx = cx + math.sin(t_local * 24.0) * 0.8 * scale * u
            hy = cy + 8.0 * scale * u
            hr = 3.0 * u
            esx, esy = 100.0 + 6.0 * u, 100.0 - 34.0 * u
            px, py = 0.0, 2.0 * scale * u
            bl_y, br_y = (-28.0 + 10.0 * u) * scale, (-28.0 + 10.0 * u) * scale
            bl_r, br_r = 19.0 * u, -19.0 * u
            msx, msy = 100.0 + 14.0 * u, 100.0 + 35.0 * u
        else:  # sad
            u = clamp((t_local - 0.4) / 1.0, 0.0, 1.0)
            u = u * u * (3.0 - 2.0 * u)
            hx, hy = cx, cy + (18.0 * u + math.sin(t_local * 1.8) * 2.5) * scale
            hr = 7.0 * u
            blink = 1.0
            if abs(t_local - 2.2) < 0.14:
                blink = 0.1 + 0.9 * (abs(t_local - 2.2) / 0.14)
            esx, esy = 100.0, (100.0 - 32.0 * u) * blink
            px, py = 0.0, 4.0 * scale * u
            bl_y, br_y = (-28.0 - 6.0 * u) * scale, (-28.0 - 6.0 * u) * scale
            bl_r, br_r = -17.0 * u, 17.0 * u
            msx, msy = 100.0, 100.0
            tu = clamp((t_local - 1.3) / 2.2, 0.0, 1.0)
            tear_p.append((f, 38.0 * scale, (10.0 + tu * 62.0) * scale))
            to = 0.0 if t_local < 1.3 else (min(1.0, (t_local - 1.3) / 0.3) * max(0.0, 1.0 - max(0.0, (t_local - 3.2) / 0.5))) * 85.0
            tear_o.append((f, to))

        head_p.append((f, hx, hy))
        head_r.append((f, hr))
        eye_s.append((f, esx, esy))
        pupil_p.append((f, px, py))
        brow_l_p.append((f, -42.0 * scale, bl_y))
        brow_l_r.append((f, bl_r))
        brow_r_p.append((f, 42.0 * scale, br_y))
        brow_r_r.append((f, br_r))
        mouth_s.append((f, msx, msy))
        t_local += step_sec

    def mk(ind: int, nm: str, parent: Optional[int], p: Any, r: Any, scl: Any, shapes: List[Dict[str, Any]], op: Any = 100) -> Dict[str, Any]:
        L: Dict[str, Any] = {
            "ddd": 0, "ind": ind, "ty": 4, "nm": f"{cid}_{nm}", "sr": 1,
            "ks": {
                "o": op if isinstance(op, dict) else {"a": 0, "k": op},
                "r": r if isinstance(r, dict) else {"a": 0, "k": r},
                "p": p if isinstance(p, dict) else {"a": 0, "k": [round(p[0], 2), round(p[1], 2), 0.0]},
                "a": {"a": 0, "k": [0.0, 0.0, 0.0]},
                "s": scl if isinstance(scl, dict) else {"a": 0, "k": [scl[0], scl[1], 100.0]},
            },
            "shapes": shapes, "ip": 0, "op": total_frames, "st": 0,
        }
        if parent is not None:
            L["parent"] = parent
        return L

    def make_scale_prop(samples: List[Tuple[int, float, float]]) -> Dict[str, Any]:
        kfs = []
        for idx, (f, sx, sy) in enumerate(samples):
            kf: Dict[str, Any] = {"t": f, "s": [round(sx, 2), round(sy, 2), 100.0]}
            if idx < len(samples) - 1:
                if stepped:
                    kf["h"] = 1
                else:
                    nx, ny = samples[idx + 1][1], samples[idx + 1][2]
                    kf["e"] = [round(nx, 2), round(ny, 2), 100.0]
                    kf["i"] = {"x": 0.667, "y": 1.0}
                    kf["o"] = {"x": 0.333, "y": 0.0}
            kfs.append(kf)
        return {"a": 1, "k": kfs}

    face_v = sc([[0, -118], [86, -84], [90, -8], [70, 68], [0, 116], [-70, 68], [-90, -8], [-86, -84]])
    face_i = sc([[-52, 0], [-20, -34], [2, -36], [16, -24], [38, 0], [20, 24], [-2, 36], [-20, 34]])
    face_o = sc([[52, 0], [20, 34], [-2, 36], [-20, 24], [-38, 0], [-16, -24], [2, -36], [20, -34]])
    shade_v = sc([[4, -118], [86, -84], [90, -8], [70, 68], [0, 116], [14, 52], [18, -14], [10, -78]])
    shade_i = sc([[0, 0], [-20, -34], [2, -36], [16, -24], [38, 0], [0, 24], [0, 24], [0, 20]])
    shade_o = sc([[52, 0], [20, 34], [-2, 36], [-20, 24], [8, -20], [2, -24], [-2, -24], [0, -20]])
    hair_v = sc([[-94, -14], [-98, -96], [-62, -148], [0, -160], [64, -148], [98, -94], [94, -14], [82, -66], [34, -84], [-16, -78], [-78, -64]])
    hair_i = sc([[0, 22], [-10, 38], [-26, 16], [-38, 0], [-30, -12], [-12, -36], [4, -22], [12, 18], [22, 6], [24, 0], [18, -14]])
    hair_o = sc([[-4, -28], [12, -36], [30, -12], [38, 0], [26, 16], [10, 38], [0, 22], [-16, -18], [-22, -4], [-24, 4], [-14, 18]])
    shoulders_v = sc([[-220, 280], [-185, 130], [-70, 95], [0, 102], [70, 95], [185, 130], [220, 280]])
    shoulders_i = sc([[0, 0], [-10, 40], [-30, 12], [-20, 0], [-25, -4], [-20, -25], [0, -40]])
    shoulders_o = sc([[-5, -45], [20, -25], [25, -4], [20, 0], [30, 12], [10, 40], [0, 0]])
    neck_v = sc([[-36, 115], [-34, 48], [34, 48], [36, 115]])
    brow_v = sc([[-22, -3], [0, -7], [22, -2], [20, 4], [0, 1], [-20, 4]])

    if emotion == "calm":
        mouth_shapes = [make_bezier_shape(sc([[-24, 0], [0, 4], [24, 0]]), sc([[-6, 0], [-10, 0], [-6, 0]]), sc([[6, 0], [10, 0], [6, 0]]), fill_hex=None, rim_hex=mouth_col, rim_width=5.5 * scale, rim_opacity=100.0, closed=False)]
    elif emotion == "fear":
        mouth_shapes = [make_ell_group(0.0, 0.0, 20.0 * scale, 9.0 * scale, mouth_col)]
    elif emotion == "angry":
        mouth_shapes = [make_bezier_shape(sc([[-28, 6], [0, -6], [28, 6]]), sc([[-6, 0], [-12, 0], [-6, 0]]), sc([[6, 0], [12, 0], [6, 0]]), fill_hex=None, rim_hex=mouth_col, rim_width=6.5 * scale, rim_opacity=100.0, closed=False)]
    else:
        mouth_shapes = [make_bezier_shape(sc([[-26, 10], [0, -4], [26, 10]]), sc([[-6, 2], [-12, 0], [-6, -2]]), sc([[6, -2], [12, 0], [6, 2]]), fill_hex=None, rim_hex=mouth_col, rim_width=5.5 * scale, rim_opacity=100.0, closed=False)]

    ind_head = start_ind
    head_shapes = [
        make_ell_group(-88.0 * scale, 2.0 * scale, 12.0 * scale, 23.0 * scale, "#9A6E4E", name="ear_l"),
        make_ell_group(88.0 * scale, 2.0 * scale, 12.0 * scale, 23.0 * scale, "#8D6345", name="ear_r"),
        make_bezier_shape(face_v, face_i, face_o, fill_hex=skin, name="face"),
        make_bezier_shape(shade_v, shade_i, shade_o, fill_hex=skin_shade, opacity=26.0, name="shade"),
        make_bezier_shape(sc([[-2, -6], [7, 24], [-7, 27], [-2, 12]]), fill_hex="#7A5337", opacity=65.0, name="nose"),
        make_bezier_shape(hair_v, hair_i, hair_o, fill_hex=hair, name="hair"),
    ]
    body_l = mk(start_ind + 9, "body", None, (cx, cy), 0, (100, 100), [
        make_bezier_shape(neck_v, fill_hex="#5A3A24", name="neck"),
        make_bezier_shape(shoulders_v, shoulders_i, shoulders_o, fill_hex=shirt, name="shirt"),
    ])
    head_l = mk(ind_head, "head", None, build_stepped_vec2_prop(head_p, stepped=stepped), build_stepped_scalar_prop(head_r, stepped=stepped), (100, 100), head_shapes)
    eye_l = mk(start_ind + 1, "eye_l", ind_head, (-40.0 * scale, -6.0 * scale), 0, make_scale_prop(eye_s), [make_ell_group(0.0, 0.0, 17.0 * scale, 10.0 * scale, sclera)])
    eye_r = mk(start_ind + 2, "eye_r", ind_head, (40.0 * scale, -6.0 * scale), 0, make_scale_prop(eye_s), [make_ell_group(0.0, 0.0, 17.0 * scale, 10.0 * scale, sclera)])
    pupil_l = mk(start_ind + 3, "pupil_l", start_ind + 1, build_stepped_vec2_prop(pupil_p, stepped=stepped), 0, (100, 100), [make_ell_group(0.0, 0.0, 6.5 * scale, 6.5 * scale, pupil), make_ell_group(2.2 * scale, -2.2 * scale, 2.0 * scale, 2.0 * scale, "#FFFFFF", opacity=75.0)])
    pupil_r = mk(start_ind + 4, "pupil_r", start_ind + 2, build_stepped_vec2_prop(pupil_p, stepped=stepped), 0, (100, 100), [make_ell_group(0.0, 0.0, 6.5 * scale, 6.5 * scale, pupil), make_ell_group(2.2 * scale, -2.2 * scale, 2.0 * scale, 2.0 * scale, "#FFFFFF", opacity=75.0)])
    brow_l = mk(start_ind + 5, "brow_l", ind_head, build_stepped_vec2_prop(brow_l_p, stepped=stepped), build_stepped_scalar_prop(brow_l_r, stepped=stepped), (100, 100), [make_bezier_shape(brow_v, fill_hex=brow_col)])
    brow_r = mk(start_ind + 6, "brow_r", ind_head, build_stepped_vec2_prop(brow_r_p, stepped=stepped), build_stepped_scalar_prop(brow_r_r, stepped=stepped), (100, 100), [make_bezier_shape(brow_v, fill_hex=brow_col)])
    mouth_l = mk(start_ind + 7, "mouth", ind_head, (0.0, 62.0 * scale), 0, make_scale_prop(mouth_s), mouth_shapes)

    out_layers = [brow_l, brow_r, pupil_l, pupil_r, eye_l, eye_r, mouth_l]
    if emotion == "sad":
        tear_l = mk(start_ind + 8, "tear", ind_head, build_stepped_vec2_prop(tear_p, stepped=stepped), 0, (100, 100), [make_bezier_shape(sc([[0, -10], [6, 2], [0, 10], [-6, 2]]), fill_hex="#C9D8E0")], op=build_stepped_scalar_prop(tear_o, stepped=stepped))
        out_layers.insert(0, tear_l)
    out_layers.extend([head_l, body_l])
    return out_layers, start_ind + 10


def build_character_lottie_layers(
    char_def: Dict[str, Any],
    placement: Dict[str, Any],
    pose_library: Dict[str, Dict[str, float]],
    palette: Dict[str, str],
    fps: int,
    step_frames: int,
    shot_start_sec: float,
    total_frames: int,
    start_ind: int,
) -> Tuple[List[Dict[str, Any]], int]:
    """Emit parented Bodymovin shape layers for one organic wayang/dark-story character."""
    cid = str(char_def["id"])
    sil = char_def.get("silhouette", {})
    scale = float(placement.get("scale", char_def.get("scale", 1.0)))
    framing = str(placement.get("framing", char_def.get("framing", "full"))).lower()
    front_closeup = framing == "front_closeup"
    face_mode = str(placement.get("face_mode", char_def.get("face_mode", "human"))).lower()
    if front_closeup and face_mode != "ghost":
        return build_human_front_closeup_layers(
            char_def, placement, palette, fps, step_frames, shot_start_sec, total_frames, start_ind
        )
    bust_only = framing in ("bust_profile", "front_closeup")
    style = str(char_def.get("style", "silhouette")).lower()
    headwear = str(sil.get("headwear", "none")).lower()

    torso_w = float(sil.get("torso_w", 64.0)) * scale
    torso_h = float(sil.get("torso_h", 116.0)) * scale
    upper_arm_len = float(sil.get("upper_arm_len", 64.0)) * scale
    lower_arm_len = float(sil.get("lower_arm_len", 60.0)) * scale
    upper_leg_len = float(sil.get("upper_leg_len", 82.0)) * scale
    lower_leg_len = float(sil.get("lower_leg_len", 80.0)) * scale
    limb_r = float(sil.get("limb_w", 17.0)) * 0.5 * scale

    fill_hex = str(char_def.get("fill", palette["silhouette"]))
    if style == "flat_cutout":
        head_hex = str(char_def.get("skin_color", palette["skin"]))
        shirt_hex = str(char_def.get("shirt_color", "#56686B"))
        pants_hex = str(char_def.get("pants_color", "#4A3B31"))
        hair_hex = str(char_def.get("hair_color", "#1E1612"))
        rim_hex = char_def.get("rim_color")
        rim_w = float(char_def.get("rim_width", 0.0))
    else:
        head_hex = fill_hex
        shirt_hex = str(char_def.get("shirt_color", fill_hex))
        pants_hex = str(char_def.get("pants_color", fill_hex))
        hair_hex = fill_hex
        rim_hex = char_def.get("rim_color")
        rim_w = float(char_def.get("rim_width", 0.0))

    foot_height = 9.0 * scale
    leg_total = upper_leg_len + lower_leg_len + foot_height

    def resolve_hip_y(obj: Dict[str, Any], fallback_y: float) -> float:
        if obj.get("ground_y") is not None:
            return float(obj["ground_y"]) - leg_total
        if obj.get("y") is not None:
            return float(obj["y"])
        return fallback_y

    default_hip_y = resolve_hip_y(placement, 720.0)
    raw_kfs = placement.get("keyframes")
    if not raw_kfs:
        raw_kfs = [
            {
                "t": 0.0,
                "x": placement.get("x", 960.0),
                "y": default_hip_y,
                "facing": placement.get("facing", "right"),
                "pose": placement.get("pose", "idle"),
                "overrides": placement.get("overrides", {}),
            }
        ]

    def resolve_pose(kf_dict: Dict[str, Any]) -> Dict[str, float]:
        pname = str(kf_dict.get("pose", placement.get("pose", "idle")))
        p = dict(DEFAULT_POSE)
        if pname in pose_library:
            p.update(pose_library[pname])
        for ok, ov in (kf_dict.get("overrides") or {}).items():
            p[ok] = float(ov)
        return p

    # Sort keyframes by local time
    sorted_kfs = sorted(raw_kfs, key=lambda k: float(k.get("t", 0.0)))
    idle_breathe = bool(placement.get("idle_breathe", char_def.get("idle_breathe", True)))
    shot_end_local = max(
        float(sorted_kfs[-1].get("t", 0.0)) + 0.5,
        float(placement.get("_shot_dur", 4.0)),
    )

    pos_samples: List[Tuple[int, float, float]] = []
    scale_samples: List[Tuple[int, float, float]] = []
    bone_samples: Dict[str, List[Tuple[int, float]]] = {k: [] for k in BONE_KEYS}

    step_sec = max(1, step_frames) / max(1, fps)
    # Sample on a clean stepped grid across the shot so poses tween smoothly at 2-9fps puppet cadence
    t_local = 0.0
    step_idx = 0
    while t_local <= shot_end_local + 1e-4:
        # Find active segment [kf_a, kf_b]
        kf_a = sorted_kfs[0]
        kf_b = sorted_kfs[0]
        for idx_k, k in enumerate(sorted_kfs):
            if float(k.get("t", 0.0)) <= t_local + 1e-4:
                kf_a = k
                kf_b = sorted_kfs[idx_k + 1] if idx_k + 1 < len(sorted_kfs) else k
            else:
                break

        ta = float(kf_a.get("t", 0.0))
        tb = float(kf_b.get("t", 0.0))
        pose_a = resolve_pose(kf_a)
        pose_b = resolve_pose(kf_b)
        xa = float(kf_a.get("x", placement.get("x", 960.0)))
        ya = resolve_hip_y(kf_a, default_hip_y)
        xb = float(kf_b.get("x", xa))
        yb = resolve_hip_y(kf_b, ya)

        mode = str(kf_b.get("mode", "tween")).lower()
        tween_dur = float(kf_b.get("tween_secs", max(0.0, tb - ta)))
        u = 0.0
        if tb > ta + 1e-4 and mode != "hold":
            start_tween = max(ta, tb - tween_dur) if "tween_secs" in kf_b else ta
            if t_local >= start_tween:
                raw_u = clamp((t_local - start_tween) / max(1e-4, tb - start_tween), 0.0, 1.0)
                u = raw_u * raw_u * (3.0 - 2.0 * raw_u)

        cur_x = xa + (xb - xa) * u
        cur_y = ya + (yb - ya) * u
        cur_pose = {k: pose_a[k] + (pose_b[k] - pose_a[k]) * u for k in DEFAULT_POSE}

        # Stepped walk cycle overlay when walking between keyframes
        if mode == "walk" and 0.02 < u < 0.98:
            phase = t_local * 5.5
            swing = math.sin(phase)
            cur_pose["upper_leg_l"] += swing * 26.0
            cur_pose["lower_leg_l"] += max(0.0, -swing) * 28.0
            cur_pose["upper_leg_r"] += -swing * 26.0
            cur_pose["lower_leg_r"] += max(0.0, swing) * 28.0
            cur_pose["upper_arm_l"] += -swing * 18.0
            cur_pose["upper_arm_r"] += swing * 12.0
            cur_pose["bob_y"] += abs(math.cos(phase)) * -6.0

        # Subtle stepped breathing & puppet life so characters never feel frozen
        if idle_breathe:
            b_wave = math.sin(t_local * 2.4 + (start_ind * 0.7))
            cur_pose["torso"] += b_wave * 1.4
            cur_pose["head"] += math.sin(t_local * 1.8 + start_ind) * 2.2
            cur_pose["upper_arm_r"] += b_wave * 2.5
            cur_pose["bob_y"] += b_wave * 1.8

        facing = str(kf_b.get("facing", kf_a.get("facing", placement.get("facing", "right")))).lower() if u > 0.5 else str(kf_a.get("facing", placement.get("facing", "right"))).lower()
        sx = -100.0 if facing == "left" else 100.0

        f = snap_global_frame(shot_start_sec, t_local, fps, step_frames, max(0, total_frames - 1))
        pos_samples.append((f, cur_x, cur_y + cur_pose["bob_y"] * scale))
        scale_samples.append((f, sx, 100.0))
        for bk in BONE_KEYS:
            bone_samples[bk].append((f, cur_pose[bk]))

        step_idx += 1
        t_local = step_idx * step_sec

    ind_root = start_ind
    ind_torso = start_ind + 1
    ind_head = start_ind + 2
    ind_uarm_l = start_ind + 3
    ind_larm_l = start_ind + 4
    ind_uarm_r = start_ind + 5
    ind_larm_r = start_ind + 6
    ind_uleg_l = start_ind + 7
    ind_lleg_l = start_ind + 8
    ind_uleg_r = start_ind + 9
    ind_lleg_r = start_ind + 10
    next_ind = start_ind + 11

    def mk_layer(
        ind: int,
        nm: str,
        parent: Optional[int],
        pos: Any,
        rot: Any,
        scl: Any,
        shapes: List[Dict[str, Any]],
    ) -> Dict[str, Any]:
        layer: Dict[str, Any] = {
            "ddd": 0,
            "ind": ind,
            "ty": 4,
            "nm": f"{cid}_{nm}",
            "sr": 1,
            "ks": {
                "o": {"a": 0, "k": 100},
                "r": rot,
                "p": pos,
                "a": {"a": 0, "k": [0.0, 0.0, 0.0]},
                "s": scl,
            },
            "shapes": shapes,
            "ip": 0,
            "op": total_frames,
            "st": 0,
        }
        if parent is not None:
            layer["parent"] = parent
        return layer

    # Torso organic Bezier
    if "custom_torso_vertices" in sil:
        tv = [[round(float(vx) * scale, 2), round(float(vy) * scale, 2)] for vx, vy in sil["custom_torso_vertices"]]
        torso_shapes = [make_bezier_shape(tv, fill_hex=shirt_hex, rim_hex=rim_hex, rim_width=rim_w)]
    else:
        tv, ti, to = organic_torso_bezier(torso_w, torso_h, bust_only=bust_only)
        torso_shapes = [
            make_bezier_shape(tv, ti, to, fill_hex=shirt_hex, rim_hex=rim_hex, rim_width=rim_w, name="torso")
        ]

    # Head organic side-profile Bezier
    head_shapes: List[Dict[str, Any]] = []
    if "custom_head_vertices" in sil:
        hv = [[round(float(vx) * scale, 2), round(float(vy) * scale, 2)] for vx, vy in sil["custom_head_vertices"]]
        head_shapes.append(make_bezier_shape(hv, fill_hex=head_hex, rim_hex=rim_hex, rim_width=rim_w))
    elif front_closeup:
        hv, hi, ho = organic_front_head_bezier(scale * 1.05)
        head_shapes.append(
            make_bezier_shape(hv, hi, ho, fill_hex=head_hex, rim_hex=rim_hex, rim_width=rim_w, name="head_front")
        )
        # Subtle ears
        es = scale * 1.05
        for side in (-1.0, 1.0):
            ev, ei, eo = organic_capsule_bezier(10.0 * es, 4.2 * es, 3.6 * es)
            ev_s = [[round(x + side * 23.0 * es, 2), round(y - 38.0 * es, 2)] for x, y in ev]
            head_shapes.append(make_bezier_shape(ev_s, ei, eo, fill_hex=head_hex, name="ear"))
    else:
        hv, hi, ho = organic_profile_head_bezier(scale * 1.05, headwear=headwear)
        head_shapes.append(
            make_bezier_shape(hv, hi, ho, fill_hex=head_hex, rim_hex=rim_hex, rim_width=rim_w, name="head_profile")
        )

    # Traditional Indonesian headwear (konde bun / peci) with smooth curves
    if headwear == "konde":
        ks = scale * 1.05
        # Smooth organic bun behind occiput (story Rawi / Mitos Sandekala)
        kv, ki, ko = organic_capsule_bezier(16.0 * ks, 13.0 * ks, 12.0 * ks, bulge=1.08)
        kv_shift = [[round(x - 27.0 * ks, 2), round(y - 44.0 * ks, 2)] for x, y in kv]
        head_shapes.append(
            make_bezier_shape(kv_shift, ki, ko, fill_hex=hair_hex, rim_hex=rim_hex, rim_width=rim_w * 0.8, name="konde")
        )
    elif headwear == "peci":
        ps = scale * 1.05
        if front_closeup:
            pv = scale_pts([(-22, -48), (22, -48), (20, -68), (-20, -68)], ps)
        else:
            pv = scale_pts([(-21, -46), (14, -46), (12, -62), (-18, -62)], ps)
        pi = scale_pts([(0, 2), (2, 0), (2, 2), (-2, 0)], ps)
        po = scale_pts([(-2, -2), (0, -2), (-2, 0), (0, 2)], ps)
        head_shapes.append(
            make_bezier_shape(pv, pi, po, fill_hex=str(sil.get("headwear_color", hair_hex)), rim_hex=rim_hex, rim_width=rim_w * 0.7, name="peci")
        )
    elif "headwear_vertices" in sil:
        hw_v = [[round(float(vx) * scale, 2), round(float(vy) * scale, 2)] for vx, vy in sil["headwear_vertices"]]
        head_shapes.append(
            make_bezier_shape(hw_v, fill_hex=str(sil.get("headwear_color", hair_hex)), rim_hex=rim_hex, rim_width=rim_w * 0.7)
        )

    static_scale = {"a": 0, "k": [100.0, 100.0, 100.0]}
    zero_rot = {"a": 0, "k": 0.0}

    root_layer = mk_layer(
        ind_root,
        "root",
        None,
        build_stepped_vec2_prop(pos_samples, stepped=(step_frames > 1)),
        zero_rot,
        build_stepped_vec2_prop(scale_samples, stepped=True),
        [],
    )
    torso_layer = mk_layer(
        ind_torso,
        "torso",
        ind_root,
        {"a": 0, "k": [0.0, 0.0, 0.0]},
        build_stepped_scalar_prop(bone_samples["torso"], stepped=(step_frames > 1)),
        static_scale,
        torso_shapes,
    )
    head_layer = mk_layer(
        ind_head,
        "head",
        ind_torso,
        {"a": 0, "k": [0.0, round(-torso_h * 0.98, 2), 0.0]},
        build_stepped_scalar_prop(bone_samples["head"], stepped=(step_frames > 1)),
        static_scale,
        head_shapes,
    )

    if bust_only:
        if front_closeup and bool(placement.get("eyes", char_def.get("eyes", True))):
            es = scale * 1.05
            eye_col = str(placement.get("eye_color", char_def.get("eye_color", "#E6D5B8")))
            blink_at = float(placement.get("blink_at", 1.3))
            blink_f0 = snap_global_frame(shot_start_sec, max(0.0, blink_at - 0.08), fps, 1, max(0, total_frames - 1))
            blink_f1 = snap_global_frame(shot_start_sec, blink_at, fps, 1, max(0, total_frames - 1))
            blink_f2 = snap_global_frame(shot_start_sec, blink_at + 0.12, fps, 1, max(0, total_frames - 1))
            eye_scale = {
                "a": 1,
                "k": [
                    {"t": 0, "s": [100.0, 100.0, 100.0], "e": [100.0, 100.0, 100.0], "i": {"x": 0.5, "y": 1.0}, "o": {"x": 0.5, "y": 0.0}},
                    {"t": blink_f0, "s": [100.0, 100.0, 100.0], "e": [100.0, 8.0, 100.0], "i": {"x": 0.5, "y": 1.0}, "o": {"x": 0.5, "y": 0.0}},
                    {"t": blink_f1, "s": [100.0, 8.0, 100.0], "e": [100.0, 100.0, 100.0], "i": {"x": 0.5, "y": 1.0}, "o": {"x": 0.5, "y": 0.0}},
                    {"t": blink_f2, "s": [100.0, 100.0, 100.0]},
                ],
            }
            eyes_layer = mk_layer(
                start_ind + 3,
                "eyes",
                ind_head,
                {"a": 0, "k": [0.0, round(-36.0 * es, 2), 0.0]},
                zero_rot,
                eye_scale,
                [
                    make_eye_shape(-8.5 * es, 0.0, 4.8 * es, 2.2 * es, eye_col, opacity=82.0),
                    make_eye_shape(8.5 * es, 0.0, 4.8 * es, 2.2 * es, eye_col, opacity=82.0),
                ],
            )
            return [eyes_layer, head_layer, torso_layer, root_layer], start_ind + 4
        return [head_layer, torso_layer, root_layer], start_ind + 3

    sh_y = round(-torso_h * 0.86, 2)
    sh_dx = round(torso_w * 0.34, 2)
    hip_dx = round(torso_w * 0.20, 2)

    uarm_v, uarm_i, uarm_o = organic_capsule_bezier(upper_arm_len, limb_r * 1.05, limb_r * 0.85)
    larm_v, larm_i, larm_o = organic_capsule_bezier(lower_arm_len, limb_r * 0.85, limb_r * 0.62)
    uleg_v, uleg_i, uleg_o = organic_capsule_bezier(upper_leg_len, limb_r * 1.25, limb_r * 0.95)
    lleg_v, lleg_i, lleg_o = organic_capsule_bezier(lower_leg_len, limb_r * 0.92, limb_r * 0.68)

    # Organic foot silhouette at bottom of lower leg
    foot_v = scale_pts([(-5, 0), (14, 2), (18, 9), (-7, 9)], scale)
    foot_v = [[round(x, 2), round(y + lower_leg_len, 2)] for x, y in foot_v]

    larm_r_shapes = [
        make_bezier_shape(larm_v, larm_i, larm_o, fill_hex=head_hex, rim_hex=rim_hex, rim_width=rim_w * 0.8, name="larm_r")
    ]
    hand_prop = placement.get("hand_prop") or char_def.get("hand_prop")
    if isinstance(hand_prop, dict) and hand_prop.get("vertices"):
        prop_v = [
            [round(float(vx) * scale, 2), round(float(vy) * scale + lower_arm_len, 2)]
            for vx, vy in hand_prop["vertices"]
        ]
        larm_r_shapes.append(
            make_bezier_shape(
                prop_v,
                fill_hex=str(hand_prop.get("color", palette["accent"])),
                rim_hex=rim_hex,
                rim_width=float(hand_prop.get("rim_width", 1.0)),
                name="hand_prop",
            )
        )

    uarm_r = mk_layer(
        ind_uarm_r, "upper_arm_r", ind_torso, {"a": 0, "k": [sh_dx, sh_y, 0.0]},
        build_stepped_scalar_prop(bone_samples["upper_arm_r"], stepped=(step_frames > 1)), static_scale,
        [make_bezier_shape(uarm_v, uarm_i, uarm_o, fill_hex=shirt_hex, rim_hex=rim_hex, rim_width=rim_w * 0.8)],
    )
    larm_r = mk_layer(
        ind_larm_r, "lower_arm_r", ind_uarm_r, {"a": 0, "k": [0.0, round(upper_arm_len, 2), 0.0]},
        build_stepped_scalar_prop(bone_samples["lower_arm_r"], stepped=(step_frames > 1)), static_scale,
        larm_r_shapes,
    )
    uarm_l = mk_layer(
        ind_uarm_l, "upper_arm_l", ind_torso, {"a": 0, "k": [-sh_dx, sh_y, 0.0]},
        build_stepped_scalar_prop(bone_samples["upper_arm_l"], stepped=(step_frames > 1)), static_scale,
        [make_bezier_shape(uarm_v, uarm_i, uarm_o, fill_hex=shirt_hex, rim_hex=rim_hex, rim_width=rim_w * 0.8)],
    )
    larm_l = mk_layer(
        ind_larm_l, "lower_arm_l", ind_uarm_l, {"a": 0, "k": [0.0, round(upper_arm_len, 2), 0.0]},
        build_stepped_scalar_prop(bone_samples["lower_arm_l"], stepped=(step_frames > 1)), static_scale,
        [make_bezier_shape(larm_v, larm_i, larm_o, fill_hex=head_hex, rim_hex=rim_hex, rim_width=rim_w * 0.8)],
    )
    uleg_r = mk_layer(
        ind_uleg_r, "upper_leg_r", ind_torso, {"a": 0, "k": [hip_dx, -2.0 * scale, 0.0]},
        build_stepped_scalar_prop(bone_samples["upper_leg_r"], stepped=(step_frames > 1)), static_scale,
        [make_bezier_shape(uleg_v, uleg_i, uleg_o, fill_hex=pants_hex, rim_hex=rim_hex, rim_width=rim_w * 0.7)],
    )
    lleg_r = mk_layer(
        ind_lleg_r, "lower_leg_r", ind_uleg_r, {"a": 0, "k": [0.0, round(upper_leg_len, 2), 0.0]},
        build_stepped_scalar_prop(bone_samples["lower_leg_r"], stepped=(step_frames > 1)), static_scale,
        [
            make_bezier_shape(lleg_v, lleg_i, lleg_o, fill_hex=pants_hex, rim_hex=rim_hex, rim_width=rim_w * 0.7),
            make_bezier_shape(foot_v, fill_hex=pants_hex),
        ],
    )
    uleg_l = mk_layer(
        ind_uleg_l, "upper_leg_l", ind_torso, {"a": 0, "k": [-hip_dx, -2.0 * scale, 0.0]},
        build_stepped_scalar_prop(bone_samples["upper_leg_l"], stepped=(step_frames > 1)), static_scale,
        [make_bezier_shape(uleg_v, uleg_i, uleg_o, fill_hex=pants_hex, rim_hex=rim_hex, rim_width=rim_w * 0.7)],
    )
    lleg_l = mk_layer(
        ind_lleg_l, "lower_leg_l", ind_uleg_l, {"a": 0, "k": [0.0, round(upper_leg_len, 2), 0.0]},
        build_stepped_scalar_prop(bone_samples["lower_leg_l"], stepped=(step_frames > 1)), static_scale,
        [
            make_bezier_shape(lleg_v, lleg_i, lleg_o, fill_hex=pants_hex, rim_hex=rim_hex, rim_width=rim_w * 0.7),
            make_bezier_shape(foot_v, fill_hex=pants_hex),
        ],
    )

    layers = [
        larm_r, uarm_r, head_layer, torso_layer,
        lleg_r, uleg_r, lleg_l, uleg_l, larm_l, uarm_l, root_layer,
    ]
    return layers, next_ind


def ensure_svg_viewbox(svg_str: str, width: int, height: int) -> str:
    """Ensure an <svg> opening tag has xmlns and exact camelCase viewBox for usvg."""
    s = svg_str.strip()
    m = re.search(r"<svg\b[^>]*>", s, flags=re.IGNORECASE)
    if not m:
        return f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {width} {height}">{s}</svg>'
    open_tag = m.group(0)
    extra = ""
    if not re.search(r"\sxmlns\s*=", open_tag, flags=re.IGNORECASE):
        extra += ' xmlns="http://www.w3.org/2000/svg"'
    if not re.search(r"\sviewBox\s*=", open_tag):
        open_tag = re.sub(r"\s+viewbox\s*=\s*(['\"]).*?\1", "", open_tag, flags=re.IGNORECASE)
        extra += f' viewBox="0 0 {width} {height}"'
    if not extra:
        return s
    patched = open_tag[:-1] + extra + ">"
    return s[: m.start()] + patched + s[m.end() :]


def materialize_svg_layer(
    svg_spec: Any,
    out_assets_dir: Path,
    asset_name: str,
    width: int,
    height: int,
    start_sec: float,
    end_sec: float,
    blur: float = 0.0,
    opacity: float = 1.0,
    blend_mode: Optional[str] = None,
    layer_name: Optional[str] = None,
) -> Dict[str, Any]:
    """Write bespoke inline SVG to an external .svg file (or reference an existing path)."""
    x = 0.0
    y = 0.0
    w = float(width)
    h = float(height)
    extra_anims: List[Dict[str, Any]] = []

    if isinstance(svg_spec, dict):
        raw_src = str(svg_spec.get("src", ""))
        x = float(svg_spec.get("x", 0.0))
        y = float(svg_spec.get("y", 0.0))
        w = float(svg_spec.get("width", width))
        h = float(svg_spec.get("height", height))
        blur = float(svg_spec.get("blur", blur))
        opacity = float(svg_spec.get("opacity", opacity))
        blend_mode = svg_spec.get("blend_mode", blend_mode)
        extra_anims = list(svg_spec.get("animations", []))
    else:
        raw_src = str(svg_spec)

    if raw_src.lstrip().startswith("<"):
        svg_text = ensure_svg_viewbox(raw_src, int(round(w)), int(round(h)))
        out_assets_dir.mkdir(parents=True, exist_ok=True)
        svg_file = out_assets_dir / f"{asset_name}.svg"
        svg_file.write_text(svg_text, encoding="utf-8")
        src_ref = f"assets/{asset_name}.svg"
    else:
        src_ref = raw_src

    layer: Dict[str, Any] = {
        "type": "svg",
        "src": src_ref,
        "x": round(x, 2),
        "y": round(y, 2),
        "width": round(w, 2),
        "height": round(h, 2),
        "opacity": round(clamp(opacity, 0.0, 1.0), 3),
        "start_sec": round(start_sec, 3),
        "end_sec": round(end_sec, 3),
    }
    if layer_name:
        layer["name"] = layer_name
    if blur > 0.0:
        layer["blur"] = round(blur, 2)
    if blend_mode:
        layer["blend_mode"] = blend_mode
    if extra_anims:
        layer["animations"] = extra_anims
    return layer


def build_camera_animations(
    cam_spec: Optional[Dict[str, Any]],
    shot_start: float,
    shot_end: float,
    fps: int,
) -> List[Dict[str, Any]]:
    if not isinstance(cam_spec, dict):
        return []
    anims: List[Dict[str, Any]] = []
    mode = str(cam_spec.get("mode", "none")).lower()
    if mode == "ken_burns":
        from_s = float(cam_spec.get("scale_from", 1.0))
        to_s = float(cam_spec.get("scale_to", 1.04))
        anims.append(
            {
                "property": "scale",
                "from": round(from_s, 4),
                "to": round(to_s, 4),
                "start_sec": round(shot_start, 3),
                "end_sec": round(shot_end, 3),
                "easing": "ease_in_out",
            }
        )
    elif mode == "pan":
        dx = float(cam_spec.get("dx", -40.0))
        anims.append(
            {
                "property": "x",
                "from": 0.0,
                "to": round(dx, 2),
                "start_sec": round(shot_start, 3),
                "end_sec": round(shot_end, 3),
                "easing": "ease_in_out",
            }
        )

    shake = cam_spec.get("stinger_shake")
    if isinstance(shake, dict):
        at = shot_start + float(shake.get("at", 0.0))
        amp = float(shake.get("amp", 14.0))
        frames = int(clamp(int(shake.get("frames", 4)), 2, 8))
        dt = 1.0 / max(1, fps)
        cur = at
        sign = 1.0
        for _ in range(frames):
            nxt = min(shot_end, cur + dt)
            if nxt > cur + 1e-4:
                anims.append(
                    {
                        "property": "x",
                        "from": round(amp * sign, 2),
                        "to": round(-amp * sign * 0.7, 2),
                        "start_sec": round(cur, 4),
                        "end_sec": round(nxt, 4),
                        "easing": "linear",
                    }
                )
            cur = nxt
            sign = -sign
    return anims


def compile_act(
    act_spec: Dict[str, Any],
    out_dir: Path,
    max_duration: Optional[float] = None,
) -> Tuple[Path, Dict[str, Any]]:
    if not isinstance(act_spec, dict):
        raise ValueError("Act spec root must be a JSON object")

    canvas_cfg = act_spec.get("canvas", {})
    width = int(canvas_cfg.get("width", 1920))
    height = int(canvas_cfg.get("height", 1080))
    fps = int(canvas_cfg.get("fps", 30))
    if width < 64 or height < 64 or fps <= 0:
        raise ValueError(f"Invalid canvas config: {width}x{height} @ {fps}fps")

    palette_name = str(act_spec.get("palette", "amber")).lower()
    if palette_name not in PALETTES:
        raise ValueError(f"Unknown palette '{palette_name}'. Valid: {sorted(PALETTES)}")
    palette = dict(PALETTES[palette_name])
    if isinstance(act_spec.get("palette_overrides"), dict):
        palette.update({str(k): str(v) for k, v in act_spec["palette_overrides"].items()})

    step_frames = int(clamp(int(act_spec.get("step_frames", 1)), 1, 15))
    pose_library: Dict[str, Dict[str, float]] = {}
    for pname, pvals in (act_spec.get("poses") or {}).items():
        if isinstance(pvals, dict):
            pose_library[str(pname)] = {str(k): float(v) for k, v in pvals.items()}

    char_library: Dict[str, Dict[str, Any]] = {}
    for ch in act_spec.get("characters") or []:
        cid = str(ch.get("id", "")).strip()
        if not cid:
            raise ValueError("Every character in 'characters' must have a non-empty 'id'")
        if cid in char_library:
            raise ValueError(f"Duplicate character id '{cid}'")
        char_library[cid] = ch

    shots = act_spec.get("shots") or []
    if not shots or not isinstance(shots, list):
        raise ValueError("Act spec must define a non-empty 'shots' list")

    shot_windows: List[Tuple[float, float, float]] = []
    cursor = 0.0
    for idx, sh in enumerate(shots):
        dur = float(sh.get("duration_secs", 4.0))
        if dur <= 0.0:
            raise ValueError(f"Shot[{idx}] duration_secs must be > 0, got {dur}")
        trans = str(sh.get("transition", "cut")).lower()
        fade_sec = 0.0
        if idx > 0 and trans == "crossfade":
            fade_sec = min(float(sh.get("crossfade_secs", 0.5)), dur * 0.45, cursor)
        start = max(0.0, cursor - fade_sec)
        end = start + dur
        shot_windows.append((start, end, fade_sec))
        cursor = end

    total_duration = round(cursor, 3)
    if max_duration is not None and total_duration > max_duration + 1e-3:
        raise ValueError(
            f"Act duration ({total_duration:.2f}s) exceeds --max-duration ({max_duration:.2f}s)"
        )
    total_act_frames = max(1, int(round(total_duration * fps)) + 1)

    out_dir.mkdir(parents=True, exist_ok=True)
    out_assets_dir = out_dir / "assets"
    out_assets_dir.mkdir(parents=True, exist_ok=True)

    scene_layers: List[Dict[str, Any]] = []

    for idx, (sh, (s_start, s_end, fade_in)) in enumerate(zip(shots, shot_windows)):
        shot_id = str(sh.get("id", f"shot_{idx:02d}")).strip() or f"shot_{idx:02d}"
        s_end = min(s_end, total_duration)

        plane_layers: List[Dict[str, Any]] = []

        # Layer 0: Backlit Sky / Radial Blencong Halo (valid `stops`-only gradient)
        halo = sh.get("halo", {})
        plane_layers.append(
            {
                "type": "rect",
                "name": f"{shot_id}_L0_halo",
                "position": "absolute",
                "x": 0.0,
                "y": 0.0,
                "width": float(width),
                "height": float(height),
                "color": palette["bg"],
                "gradient": {
                    "type": "radial",
                    "stops": [
                        {"offset": 0.0, "color": str(halo.get("inner", palette["halo_inner"]))},
                        {"offset": 0.52, "color": str(halo.get("mid", palette["halo_mid"]))},
                        {"offset": 1.0, "color": str(halo.get("outer", palette["halo_outer"]))},
                    ],
                },
                "start_sec": round(s_start, 3),
                "end_sec": round(s_end, 3),
            }
        )

        # Layer 1: Distant Atmospheric Plane (blur 4..8px)
        if sh.get("distant_svg") is not None:
            plane_layers.append(
                materialize_svg_layer(
                    sh["distant_svg"],
                    out_assets_dir,
                    f"{shot_id}_L1_distant",
                    width,
                    height,
                    s_start,
                    s_end,
                    blur=float(sh.get("distant_blur", 6.0)),
                    opacity=0.92,
                    layer_name=f"{shot_id}_L1_distant",
                )
            )

        # Layer 2: Midground Set
        if sh.get("midground_svg") is not None:
            plane_layers.append(
                materialize_svg_layer(
                    sh["midground_svg"],
                    out_assets_dir,
                    f"{shot_id}_L2_midground",
                    width,
                    height,
                    s_start,
                    s_end,
                    blur=float(sh.get("midground_blur", 0.0)),
                    opacity=1.0,
                    layer_name=f"{shot_id}_L2_midground",
                )
            )

        # Layer 3: Hero Rig Plane (Bodymovin Lottie aligned to global timeline)
        placements = sh.get("characters") or []
        if placements:
            lottie_layers: List[Dict[str, Any]] = []
            next_ind = 1
            for pl in placements:
                cid = str(pl.get("id", "")).strip()
                if cid not in char_library:
                    raise ValueError(f"Shot '{shot_id}' references unknown character '{cid}'")
                pl_with_dur = dict(pl)
                pl_with_dur["_shot_dur"] = max(0.1, s_end - s_start)
                ch_layers, next_ind = build_character_lottie_layers(
                    char_library[cid],
                    pl_with_dur,
                    pose_library,
                    palette,
                    fps,
                    int(sh.get("step_frames", step_frames)),
                    s_start,
                    total_act_frames,
                    next_ind,
                )
                lottie_layers.extend(ch_layers)

            lottie_doc = {
                "v": "5.7.4",
                "fr": fps,
                "ip": 0,
                "op": total_act_frames,
                "w": width,
                "h": height,
                "nm": f"{shot_id}_rig",
                "ddd": 0,
                "assets": [],
                "layers": lottie_layers,
            }
            rig_file = out_assets_dir / f"{shot_id}_rig.json"
            rig_file.write_text(json.dumps(lottie_doc, indent=2), encoding="utf-8")

            plane_layers.append(
                {
                    "type": "lottie",
                    "name": f"{shot_id}_L3_hero_rig",
                    "position": "absolute",
                    "src": f"assets/{shot_id}_rig.json",
                    "x": 0.0,
                    "y": 0.0,
                    "width": float(width),
                    "height": float(height),
                    "loop_animation": False,
                    "start_sec": round(s_start, 3),
                    "end_sec": round(s_end, 3),
                }
            )

        for p_idx, prop_spec in enumerate(sh.get("props_svg") or []):
            plane_layers.append(
                materialize_svg_layer(
                    prop_spec,
                    out_assets_dir,
                    f"{shot_id}_L3_prop_{p_idx:02d}",
                    width,
                    height,
                    s_start,
                    s_end,
                    layer_name=f"{shot_id}_L3_prop_{p_idx:02d}",
                )
            )

        # Layer 4: Practical Light & FX (`blend_mode: "screen"`)
        for l_idx, lt in enumerate(sh.get("lights") or []):
            lx = float(lt.get("x", width * 0.5))
            ly = float(lt.get("y", height * 0.5))
            lr = float(lt.get("r", 160.0))
            lcol = str(lt.get("color", palette["accent"]))
            lop = float(lt.get("opacity", 0.55))
            plane_layers.append(
                {
                    "type": "circle",
                    "name": f"{shot_id}_L4_light_{l_idx:02d}",
                    "position": "absolute",
                    "cx": round(lx, 2),
                    "cy": round(ly, 2),
                    "r": round(lr, 2),
                    "color": lcol,
                    "gradient": {
                        "type": "radial",
                        "stops": [
                            {"offset": 0.0, "color": lcol},
                            {"offset": 1.0, "color": "#00000000"},
                        ],
                    },
                    "opacity": round(clamp(lop, 0.0, 1.0), 3),
                    "blend_mode": "screen",
                    "start_sec": round(s_start, 3),
                    "end_sec": round(s_end, 3),
                }
            )

        # Layer 5: Foreground Framing (blur 8..16px) + Radial Edge Vignette
        if sh.get("foreground_svg") is not None:
            plane_layers.append(
                materialize_svg_layer(
                    sh["foreground_svg"],
                    out_assets_dir,
                    f"{shot_id}_L5_foreground",
                    width,
                    height,
                    s_start,
                    s_end,
                    blur=float(sh.get("foreground_blur", 10.0)),
                    opacity=0.95,
                    layer_name=f"{shot_id}_L5_foreground",
                )
            )

        vig_strength = float(sh.get("vignette", 0.48))
        if vig_strength > 0.0:
            plane_layers.append(
                {
                    "type": "rect",
                    "name": f"{shot_id}_L5_vignette",
                    "position": "absolute",
                    "x": 0.0,
                    "y": 0.0,
                    "width": float(width),
                    "height": float(height),
                    "color": "#00000000",
                    "gradient": {
                        "type": "radial",
                        "stops": [
                            {"offset": 0.0, "color": "#00000000"},
                            {"offset": 0.62, "color": "#00000018"},
                            {"offset": 1.0, "color": palette["bg"]},
                        ],
                    },
                    "opacity": round(clamp(vig_strength, 0.0, 1.0), 3),
                    "start_sec": round(s_start, 3),
                    "end_sec": round(s_end, 3),
                }
            )

        for pl_layer in plane_layers:
            pl_layer.setdefault("position", "absolute")

        shot_anims = build_camera_animations(sh.get("camera"), s_start, s_end, fps)
        if fade_in > 0.0:
            shot_anims.append(
                {
                    "property": "opacity",
                    "from": 0.0,
                    "to": 1.0,
                    "start_sec": round(s_start, 3),
                    "end_sec": round(min(s_end, s_start + fade_in), 3),
                    "easing": "ease_in_out",
                }
            )

        shot_container: Dict[str, Any] = {
            "type": "container",
            "name": f"shot_{idx:02d}_{shot_id}",
            "x": 0.0,
            "y": 0.0,
            "width": float(width),
            "height": float(height),
            "clip": True,
            "start_sec": round(s_start, 3),
            "end_sec": round(s_end, 3),
            "children": plane_layers,
        }
        if shot_anims:
            shot_container["animations"] = shot_anims

        scene_layers.append(shot_container)

    # Audio pass-through with automatic `trim_end_sec <= canvas.duration_secs`
    audio_tracks: List[Dict[str, Any]] = []
    for a in act_spec.get("audio") or []:
        src = str(a.get("src", "")).strip()
        if not src:
            continue
        start_sec = max(0.0, float(a.get("start_sec", 0.0)))
        raw_trim_end = a.get("trim_end_sec")
        trim_end = (
            min(float(raw_trim_end), total_duration)
            if raw_trim_end is not None
            else total_duration
        )
        track: Dict[str, Any] = {
            "src": src,
            "start_sec": round(start_sec, 3),
            "volume": round(float(a.get("volume", 1.0)), 3),
            "trim_end_sec": round(trim_end, 3),
        }
        if a.get("trim_start_sec") is not None:
            track["trim_start_sec"] = round(float(a["trim_start_sec"]), 3)
        audio_tracks.append(track)

    scene_doc: Dict[str, Any] = {
        "schema_version": "1.2",
        "canvas": {
            "width": width,
            "height": height,
            "fps": fps,
            "duration_secs": total_duration,
            "background": palette["bg"],
        },
        "audio": audio_tracks,
        "layers": scene_layers,
    }

    # Emit transparent shot_windows manifest so crossfade overlaps are explicit before render.
    manifest = {
        "total_duration_secs": total_duration,
        "local_only_over_60s": total_duration > 60.0,
        "shot_windows": [
            {
                "index": i,
                "id": str(sh.get("id", f"shot_{i:02d}")),
                "transition": str(sh.get("transition", "cut")).lower(),
                "start_sec": round(s_start, 3),
                "end_sec": round(min(s_end, total_duration), 3),
                "fade_in_sec": round(fade_in, 3),
            }
            for i, (sh, (s_start, s_end, fade_in)) in enumerate(zip(shots, shot_windows))
        ],
    }
    (out_dir / "shot_windows.json").write_text(json.dumps(manifest, indent=2), encoding="utf-8")

    scene_path = out_dir / "scene.json"
    scene_path.write_text(json.dumps(scene_doc, indent=2), encoding="utf-8")
    return scene_path, scene_doc


def main() -> int:
    parser = argparse.ArgumentParser(
        description="Compile a Dark-Story multi-shot Act JSON into organic Bezier Lottie rigs + rustren Schema 1.2 scene.json"
    )
    parser.add_argument("act_json", help="Path to *.act.json specification")
    parser.add_argument("--out-dir", "-o", required=True, help="Output directory for scene.json and assets/")
    parser.add_argument(
        "--max-duration",
        type=float,
        default=None,
        help="Optional max Act duration in seconds (default: unlimited for local renders; set 60 for VPS)",
    )
    args = parser.parse_args()

    act_path = Path(args.act_json)
    act_spec = json.loads(act_path.read_text(encoding="utf-8"))
    scene_path, scene_doc = compile_act(act_spec, Path(args.out_dir), max_duration=args.max_duration)
    if scene_doc["canvas"]["duration_secs"] > 60.0:
        print(
            "  note: Act duration exceeds 60s VPS/API limit; render locally via `rustren render`."
        )

    print(
        f"dark-story rig_builder: compiled {len(scene_doc['layers'])} shot(s), "
        f"{scene_doc['canvas']['duration_secs']:.2f}s "
        f"({scene_doc['canvas']['width']}x{scene_doc['canvas']['height']} @ {scene_doc['canvas']['fps']}fps) "
        f"-> {scene_path}"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
