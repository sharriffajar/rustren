#!/usr/bin/env python3
"""Native rustren Stick-Figure Semantic Blueprint Compiler (Lottie + Schema 1.2).

Zero external dependencies (Python 3.9+ stdlib only — Termux/Android ready).
Compiles a ~25-line semantic intent JSON into:
  1. assets_lottie.json — Pure Bodymovin Lottie JSON for all heavy vector geometry & motion
     (articulated stick-figure limbs, facial expressions, hats/hair, props, dotted arrows)
  2. scene.json — 100% editable rustren Schema 1.2 scene
     (background stage, native "lottie" layer, title/answer, collision-aware speech bubbles, name tags)
"""

from __future__ import annotations

import argparse
import json
import math
import os
import random
from typing import Any, Dict, List, Optional, Tuple

VALID_SCENES = {"night", "street", "room", "plain"}
VALID_PROPS = {"house", "tree", "lamp", "ball", "table"}
VALID_ACTIONS = {"walk", "run", "wave", "look", "point", "surprised", "laugh", "idle"}
VALID_HATS = {None, "none", "cap", "hair"}
VALID_FACINGS = {None, "left", "right"}

INK_RGBA = [0.106, 0.106, 0.122, 1.0]  # #1B1B1F


def clamp(x: float, lo: float = 0.0, hi: float = 1.0) -> float:
    return max(lo, min(hi, x))


def lerp(a: float, b: float, u: float) -> float:
    return a + (b - a) * u


def ease_io(u: float) -> float:
    u = clamp(u)
    return u * u * (3.0 - 2.0 * u)


def require_finite_num(val: Any, name: str) -> float:
    if isinstance(val, bool) or not isinstance(val, (int, float)):
        raise ValueError(f"{name} must be a finite number, got {type(val).__name__}")
    fval = float(val)
    if not math.isfinite(fval):
        raise ValueError(f"{name} must be finite, got {val}")
    return fval


def optional_list(spec: Dict[str, Any], key: str) -> List[Dict[str, Any]]:
    raw = spec.get(key)
    if raw is None:
        return []
    if not isinstance(raw, list):
        raise ValueError(f"'{key}' must be a list or null, got {type(raw).__name__}")
    return raw


def hex_rgba(h: str, alpha: float = 1.0) -> List[float]:
    if not isinstance(h, str):
        raise ValueError(f"Expected hex color string, got {type(h).__name__}")
    s = h.strip().lstrip("#")
    if len(s) == 3:
        r, g, b = (int(s[i] * 2, 16) / 255.0 for i in range(3))
    elif len(s) == 6:
        r, g, b = (int(s[i:i + 2], 16) / 255.0 for i in (0, 2, 4))
    else:
        raise ValueError(f"Invalid hex color '{h}'")
    return [round(r, 4), round(g, 4), round(b, 4), round(clamp(alpha), 3)]


def parse_size(size_str: str) -> Tuple[int, int]:
    parts = str(size_str or "1080x1920").lower().replace("×", "x").split("x")
    if len(parts) != 2:
        raise ValueError(f"Invalid size '{size_str}', expected WIDTHxHEIGHT")
    w, h = int(parts[0]), int(parts[1])
    w -= w % 2
    h -= h % 2
    if w < 64 or h < 64:
        raise ValueError(f"Canvas dimensions must be at least 64x64 after even-rounding, got {w}x{h}")
    return w, h


def split_wrap(text: str, max_chars: int) -> List[str]:
    out_lines: List[str] = []
    for para in text.split("\n"):
        words = para.split()
        cur = ""
        for w_tok in words:
            cand = (cur + " " + w_tok).strip()
            if cur and len(cand) > max_chars:
                out_lines.append(cur)
                cur = w_tok
            else:
                cur = cand
        if cur:
            out_lines.append(cur)
    return out_lines


def validate_spec(spec: Dict[str, Any]) -> Tuple[int, int, int, float]:
    if not isinstance(spec, dict):
        raise ValueError("Spec root must be a JSON object")
    w, h = parse_size(spec.get("size", "1080x1920"))

    raw_fps = spec.get("fps", 30)
    if isinstance(raw_fps, bool) or not isinstance(raw_fps, int) or raw_fps <= 0:
        raise ValueError(f"fps must be a positive integer, got {raw_fps!r}")
    fps = raw_fps

    scene = str(spec.get("scene", "night")).lower()
    if scene not in VALID_SCENES:
        raise ValueError(f"Unsupported scene '{scene}'. Valid: {sorted(VALID_SCENES)}")
    if scene == "plain" and spec.get("background") is not None:
        hex_rgba(spec["background"])

    for pr in optional_list(spec, "props"):
        ptype = str(pr.get("type", "")).lower()
        if ptype not in VALID_PROPS:
            raise ValueError(f"Unsupported prop type '{ptype}'. Valid: {sorted(VALID_PROPS)}")
        require_finite_num(pr.get("x", 0.5), "prop.x")
        if require_finite_num(pr.get("scale", 1.0), "prop.scale") <= 0:
            raise ValueError("prop.scale must be > 0")
        if pr.get("color") is not None:
            hex_rgba(pr["color"])

    figs = optional_list(spec, "figures")
    if not figs:
        raise ValueError("Spec must define at least one figure")
    fig_ids = set()
    for f in figs:
        fid = str(f.get("id", "")).strip()
        if not fid:
            raise ValueError("Every figure must have a non-empty 'id'")
        if fid in fig_ids:
            raise ValueError(f"Duplicate figure id '{fid}'")
        fig_ids.add(fid)
        require_finite_num(f.get("x", 0.5), f"figure '{fid}' x")
        if require_finite_num(f.get("scale", 1.0), f"figure '{fid}' scale") <= 0:
            raise ValueError(f"figure '{fid}' scale must be > 0")
        hat_raw = f.get("hat", None)
        hat = None if hat_raw is None else str(hat_raw).lower()
        if hat not in VALID_HATS:
            raise ValueError(f"Unsupported hat '{hat_raw}' on figure '{fid}'. Valid: cap, hair, none")
        facing_raw = f.get("facing", None)
        facing = None if facing_raw is None else str(facing_raw).lower()
        if facing not in VALID_FACINGS:
            raise ValueError(f"Unsupported facing '{facing_raw}' on figure '{fid}'. Valid: left, right")
        if f.get("head") is not None:
            hex_rgba(f["head"])
        if f.get("hatColor") is not None:
            hex_rgba(f["hatColor"])

    last_end = 0.0
    for b in optional_list(spec, "beats"):
        who = str(b.get("who", ""))
        if who not in fig_ids:
            raise ValueError(f"Beat references unknown figure id '{who}'")
        act = str(b.get("do", "idle")).lower()
        if act not in VALID_ACTIONS:
            raise ValueError(f"Unsupported beat action '{act}'. Valid: {sorted(VALID_ACTIONS)}")
        at_s = require_finite_num(b.get("at", 0.0), "beat.at")
        dur_s = require_finite_num(b.get("for", 1.2), "beat.for")
        if at_s < 0 or dur_s <= 0:
            raise ValueError(f"Invalid beat timing at={at_s}, for={dur_s}")
        to_raw = b.get("to")
        if isinstance(to_raw, (int, float)) or isinstance(to_raw, bool):
            require_finite_num(to_raw, "beat.to")
        last_end = max(last_end, at_s + dur_s)

    for a in optional_list(spec, "arrows"):
        if str(a.get("from", "")) not in fig_ids or str(a.get("to", "")) not in fig_ids:
            raise ValueError(f"Arrow references unknown figure id: {a}")
        a_at = require_finite_num(a.get("at", 0.0), "arrow.at")
        a_for = require_finite_num(a.get("for", 0.5), "arrow.for")
        a_hold = require_finite_num(a.get("hold", 0.9), "arrow.hold")
        if a_at < 0 or a_for <= 0 or a_hold < 0:
            raise ValueError(f"Invalid arrow timing at={a_at}, for={a_for}, hold={a_hold}")
        if a.get("color") is not None:
            hex_rgba(a["color"])
        last_end = max(last_end, a_at + a_for)

    if spec.get("answerAt") is not None:
        if require_finite_num(spec["answerAt"], "answerAt") < 0:
            raise ValueError("answerAt must be >= 0")

    raw_dur = spec.get("duration", max(5.0, last_end + 1.3))
    duration = require_finite_num(raw_dur, "duration")
    if duration <= 0:
        raise ValueError(f"duration must be > 0, got {duration}")
    if int(round(duration * fps)) < 1:
        raise ValueError(f"duration * fps must produce at least 1 frame (got duration={duration}, fps={fps})")

    return w, h, fps, round(duration, 3)


# ---------------- Kinematics & Timeline Engine ----------------

def build_timelines(spec: Dict[str, Any], W: int, H: int):
    U = min(W / 1080.0, H / 1350.0)
    P = H >= W * 1.2
    GY = H * (0.75 if P else 0.84)
    FS = (1.34 * W / 1080.0) if P else (0.40 * H / 504.0)

    figs = []
    by_id: Dict[str, Dict[str, Any]] = {}
    for idx, raw in enumerate(optional_list(spec, "figures")):
        hat_raw = raw.get("hat")
        hat_norm = None if hat_raw is None else str(hat_raw).lower()
        facing_raw = raw.get("facing")
        facing_norm = None if facing_raw is None else str(facing_raw).lower()
        x0 = float(raw.get("x", 0.5))
        f = {
            "id": str(raw["id"]).strip(),
            "idx": idx,
            "x0": x0,
            "label": raw.get("label"),
            "scale": float(raw.get("scale", 1.0)),
            "hat": None if hat_norm in (None, "none") else hat_norm,
            "hatColor": str(raw.get("hatColor") or "#E2574C"),
            "head": str(raw.get("head") or "#FFFFFF"),
            "facing0": -1 if facing_norm == "left" else (1 if facing_norm == "right" else (1 if x0 <= 0.5 else -1)),
            "moves": [],
        }
        figs.append(f)
        by_id[f["id"]] = f

    beats = []
    for raw in optional_list(spec, "beats"):
        b = dict(raw)
        b["s"] = float(raw.get("at", 0.0))
        b["d0"] = max(0.2, float(raw.get("for", 1.2)))
        b["d"] = b["d0"]
        b["who"] = str(raw["who"])
        b["do"] = str(raw.get("do", "idle")).lower()
        b["hold"] = False
        beats.append(b)
    beats.sort(key=lambda b: b["s"])

    # Hold final expressive pose to end
    no_hold = {"walk", "run"}
    for f in figs:
        mine = [b for b in beats if b["who"] == f["id"]]
        if mine:
            last = mine[-1]
            if last["do"] not in no_hold:
                last["d"] = 999.0
                last["hold"] = True

    def x_at(f: Dict[str, Any], t: float) -> float:
        x = f["x0"]
        for s0, e0, x0, x1 in f["moves"]:
            if t >= e0:
                x = x1
            elif t > s0:
                return lerp(x0, x1, ease_io((t - s0) / max(1e-6, e0 - s0)))
        return x

    # Build horizontal movement tracks chronologically so walk/run targeting another figure uses current x_at()
    for b in beats:
        if b["do"] in ("walk", "run") and b.get("to") is not None:
            f = by_id[b["who"]]
            cur_x = x_at(f, b["s"])
            to_raw = b["to"]
            if isinstance(to_raw, (int, float)):
                tx = float(to_raw)
            elif str(to_raw) in by_id:
                other_x = x_at(by_id[str(to_raw)], b["s"])
                tx = other_x + (-0.16 if other_x > cur_x else 0.16)
            else:
                tx = cur_x
            f["moves"].append((b["s"], b["s"] + b["d0"], cur_x, tx))

    def facing_at(f: Dict[str, Any], t: float) -> int:
        fc = f["facing0"]
        events: List[Tuple[float, int]] = []
        for s0, _e0, x0, x1 in f["moves"]:
            if abs(x1 - x0) > 1e-4:
                events.append((s0, 1 if x1 > x0 else -1))
        for b in beats:
            if b["who"] == f["id"] and b["do"] in ("look", "point") and b.get("to") is not None:
                to_raw = b["to"]
                tx = float(to_raw) if isinstance(to_raw, (int, float)) else (x_at(by_id[str(to_raw)], b["s"]) if str(to_raw) in by_id else x_at(f, b["s"]))
                fx = x_at(f, b["s"])
                if abs(tx - fx) > 1e-4:
                    events.append((b["s"], 1 if tx > fx else -1))
        events.sort(key=lambda e: e[0])
        for ts, d in events:
            if ts <= t:
                fc = d
        return fc

    def pose_at(f: Dict[str, Any], t: float) -> Dict[str, Any]:
        br = math.sin((t + f["idx"] * 0.7) * 2.0 * math.pi / 1.6)
        p = {
            "lean": 0.0, "lift": 2.0 * br, "jump": 0.0, "dx": 0.0, "turn": 0.0,
            "armL": [104.0 + 2.5 * br, 98.0 + 3.0 * br],
            "armR": [76.0 - 2.5 * br, 82.0 - 3.0 * br],
            "legL": [100.0, 94.0],
            "legR": [80.0, 86.0],
            "eyes": "open",
            "mouth": "smile",
        }
        fc = facing_at(f, t)
        for b in beats:
            if b["who"] != f["id"] or t < b["s"] or t > b["s"] + b["d"]:
                continue
            u = t - b["s"]
            w = ease_io(u / 0.18) if b["hold"] else min(ease_io(u / 0.18), ease_io((b["d"] - u) / 0.22))
            act = b["do"]
            if act == "walk":
                ph = 2.0 * math.pi * u / 0.62
                s, c = math.sin(ph), math.cos(ph)
                p["legL"] = [lerp(p["legL"][0], 90 + 26 * s, w), lerp(p["legL"][1], 90 + 26 * s + 26 * max(0.0, -c), w)]
                p["legR"] = [lerp(p["legR"][0], 90 - 26 * s, w), lerp(p["legR"][1], 90 - 26 * s + 26 * max(0.0, c), w)]
                p["armL"] = [lerp(p["armL"][0], 90 - 24 * s, w), lerp(p["armL"][1], 70 - 24 * s, w)]
                p["armR"] = [lerp(p["armR"][0], 90 + 24 * s, w), lerp(p["armR"][1], 70 + 24 * s, w)]
                p["lift"] = lerp(p["lift"], 7.0 * abs(s), w)
                p["lean"] = lerp(p["lean"], 4.0, w)
            elif act == "run":
                ph = 2.0 * math.pi * u / 0.42
                s, c = math.sin(ph), math.cos(ph)
                p["legL"] = [lerp(p["legL"][0], 90 + 40 * s, w), lerp(p["legL"][1], 95 + 40 * s + 50 * max(0.0, -c), w)]
                p["legR"] = [lerp(p["legR"][0], 90 - 40 * s, w), lerp(p["legR"][1], 95 - 40 * s + 50 * max(0.0, c), w)]
                p["armL"] = [lerp(p["armL"][0], 90 - 45 * s, w), lerp(p["armL"][1], 20 - 45 * s, w)]
                p["armR"] = [lerp(p["armR"][0], 90 + 45 * s, w), lerp(p["armR"][1], 20 + 45 * s, w)]
                p["lift"] = lerp(p["lift"], 14.0 * abs(s), w)
                p["lean"] = lerp(p["lean"], 11.0, w)
                p["mouth"] = "O"
            elif act == "wave":
                sw = math.sin(2.0 * math.pi * u / 0.42)
                p["armR"] = [lerp(p["armR"][0], -52.0, w), lerp(p["armR"][1], -95.0 + 30.0 * sw, w)]
                if w > 0.4:
                    p["mouth"] = "grin"
            elif act == "look":
                p["turn"] = lerp(p["turn"], 0.85, w)
            elif act == "point":
                p["armR"] = [lerp(p["armR"][0], -8.0, w), lerp(p["armR"][1], -12.0, w)]
                p["turn"] = lerp(p["turn"], 0.75, w)
            elif act == "surprised":
                q = ease_io(u / 0.18)
                p["armL"] = [lerp(p["armL"][0], 205.0, q * w), lerp(p["armL"][1], 150.0, q * w)]
                p["armR"] = [lerp(p["armR"][0], -25.0, q * w), lerp(p["armR"][1], 30.0, q * w)]
                p["dx"] = lerp(p["dx"], -14.0 * q, w)
                p["jump"] = lerp(p["jump"], 28.0 * math.sin(math.pi * clamp(u / 0.35)), w)
                if w > 0.35:
                    p["eyes"] = "wide"
                    p["mouth"] = "O"
            elif act == "laugh":
                sw = abs(math.sin(2.0 * math.pi * u / 0.28))
                p["lift"] = lerp(p["lift"], 7.0 * sw, w)
                p["armL"] = [lerp(p["armL"][0], 122.0, w), lerp(p["armL"][1], 62.0, w)]
                p["armR"] = [lerp(p["armR"][0], 58.0, w), lerp(p["armR"][1], 118.0, w)]
                if w > 0.35:
                    p["eyes"] = "happy"
                    p["mouth"] = "grin"
        p["facing"] = fc
        return p

    return U, GY, FS, figs, by_id, beats, x_at, pose_at


# ---------------- Pure Bodymovin Lottie Helpers ----------------

def lottie_path_obj(pts: List[Tuple[float, float]], closed: bool = False) -> Dict[str, Any]:
    v = [[round(x, 2), round(y, 2)] for x, y in pts]
    z = [[0.0, 0.0] for _ in pts]
    return {"c": closed, "v": v, "i": z, "o": z}


def circle_poly(cx: float, cy: float, r: float, n: int = 20) -> List[Tuple[float, float]]:
    return [(cx + r * math.cos(2.0 * math.pi * i / n), cy + r * math.sin(2.0 * math.pi * i / n)) for i in range(n)]


def closed_circle_stroke(cx: float, cy: float, r: float, n_pts: int = 10) -> List[Tuple[float, float]]:
    """Return n_pts vertices where last vertex equals first (closes an open-stroke 'O' cleanly)."""
    segs = max(3, n_pts - 1)
    return [(cx + r * math.cos(2.0 * math.pi * i / segs), cy + r * math.sin(2.0 * math.pi * i / segs)) for i in range(n_pts)]


def happy_eye_poly(cx: float, cy: float, r: float) -> List[Tuple[float, float]]:
    """10-vertex upward curved squint polygon matching circle_poly(n=10) topology for laughing eyes."""
    top = [(cx + r * 1.25 * math.cos(lerp(math.pi * 1.15, math.pi * 1.85, i / 4)),
            cy + 4.0 + r * 1.15 * math.sin(lerp(math.pi * 1.15, math.pi * 1.85, i / 4))) for i in range(5)]
    bot = [(cx + r * 1.25 * math.cos(lerp(math.pi * 1.85, math.pi * 1.15, i / 4)),
            cy + 9.0 + r * 0.75 * math.sin(lerp(math.pi * 1.85, math.pi * 1.15, i / 4))) for i in range(5)]
    return top + bot


def arc_poly(cx: float, cy: float, r: float, a0: float, a1: float, n: int = 9) -> List[Tuple[float, float]]:
    return [(cx + r * math.cos(lerp(a0, a1, i / n)), cy + r * math.sin(lerp(a0, a1, i / n))) for i in range(n + 1)]


def static_shape_group(nm: str, pts: List[Tuple[float, float]], closed: bool,
                       fill_rgba: Optional[List[float]] = None,
                       stroke_rgba: Optional[List[float]] = None, sw: float = 8.0) -> Dict[str, Any]:
    items: List[Dict[str, Any]] = [
        {"ty": "sh", "ks": {"a": 0, "k": lottie_path_obj(pts, closed)}}
    ]
    if fill_rgba is not None:
        items.append({"ty": "fl", "c": {"a": 0, "k": fill_rgba[:3] + [1.0]}, "o": {"a": 0, "k": round(fill_rgba[3] * 100.0, 1)}})
    if stroke_rgba is not None:
        items.append({"ty": "st", "c": {"a": 0, "k": stroke_rgba[:3] + [1.0]}, "o": {"a": 0, "k": round(stroke_rgba[3] * 100.0, 1)}, "w": {"a": 0, "k": round(sw, 2)}, "lc": 2, "lj": 2})
    items.append({"ty": "tr", "p": {"a": 0, "k": [0, 0]}, "a": {"a": 0, "k": [0, 0]}, "s": {"a": 0, "k": [100, 100]}, "r": {"a": 0, "k": 0}, "o": {"a": 0, "k": 100}})
    return {"ty": "gr", "nm": nm, "it": items}


def anim_path_group(nm: str, keyframes: List[Tuple[int, List[Tuple[float, float]]]], closed: bool,
                    fill_rgba: Optional[List[float]] = None,
                    stroke_rgba: Optional[List[float]] = None, sw: float = 12.0) -> Dict[str, Any]:
    kfs = []
    for idx, (fr, pts) in enumerate(keyframes):
        entry: Dict[str, Any] = {"t": fr, "s": [lottie_path_obj(pts, closed)]}
        if idx + 1 < len(keyframes):
            entry["i"] = {"x": [0.5], "y": [1.0]}
            entry["o"] = {"x": [0.5], "y": [0.0]}
        kfs.append(entry)
    items: List[Dict[str, Any]] = [{"ty": "sh", "ks": {"a": 1, "k": kfs}}]
    if fill_rgba is not None:
        items.append({"ty": "fl", "c": {"a": 0, "k": fill_rgba[:3] + [1.0]}, "o": {"a": 0, "k": round(fill_rgba[3] * 100.0, 1)}})
    if stroke_rgba is not None:
        items.append({"ty": "st", "c": {"a": 0, "k": stroke_rgba[:3] + [1.0]}, "o": {"a": 0, "k": round(stroke_rgba[3] * 100.0, 1)}, "w": {"a": 0, "k": round(sw, 2)}, "lc": 2, "lj": 2})
    items.append({"ty": "tr", "p": {"a": 0, "k": [0, 0]}, "a": {"a": 0, "k": [0, 0]}, "s": {"a": 0, "k": [100, 100]}, "r": {"a": 0, "k": 0}, "o": {"a": 0, "k": 100}})
    return {"ty": "gr", "nm": nm, "it": items}


def make_layer(ind: int, nm: str, op_frames: int, shapes: List[Dict[str, Any]], ip: int = 0) -> Dict[str, Any]:
    return {
        "ddd": 0, "ind": ind, "ty": 4, "nm": nm, "sr": 1, "ip": ip, "op": op_frames, "st": 0, "bm": 0,
        "ks": {
            "o": {"a": 0, "k": 100}, "r": {"a": 0, "k": 0},
            "p": {"a": 0, "k": [0, 0, 0]}, "a": {"a": 0, "k": [0, 0, 0]}, "s": {"a": 0, "k": [100, 100, 100]},
        },
        "shapes": shapes,
    }


def build_prop_shapes(pr: Dict[str, Any], W: int, U: float, GY: float) -> List[Dict[str, Any]]:
    ptype = str(pr["type"]).lower()
    x = float(pr.get("x", 0.5)) * W
    k = U * float(pr.get("scale", 1.0))
    sw = 8.5 * k
    col = pr.get("color")
    out: List[Dict[str, Any]] = []

    def pt(dx: float, dy: float) -> Tuple[float, float]:
        return (x + dx * k, GY + dy * k)

    if ptype == "house":
        out.append(static_shape_group("house_wall", [pt(-200, -350), pt(200, -350), pt(200, 0), pt(-200, 0)], True, hex_rgba(col or "#FFD9A8"), INK_RGBA, sw))
        out.append(static_shape_group("house_roof", [pt(-240, -340), pt(0, -560), pt(240, -340)], True, hex_rgba("#E2574C"), INK_RGBA, sw))
        out.append(static_shape_group("house_door", [pt(-55, -185), pt(55, -185), pt(55, 0), pt(-55, 0)], True, hex_rgba("#B0743F"), INK_RGBA, sw))
        out.append(static_shape_group("house_winL", [pt(-165, -280), pt(-85, -280), pt(-85, -205), pt(-165, -205)], True, hex_rgba("#BFE6FF"), INK_RGBA, sw))
        out.append(static_shape_group("house_winR", [pt(85, -280), pt(165, -280), pt(165, -205), pt(85, -205)], True, hex_rgba("#BFE6FF"), INK_RGBA, sw))
    elif ptype == "tree":
        out.append(static_shape_group("tree_trunk", [pt(-22, -250), pt(22, -250), pt(22, 0), pt(-22, 0)], True, hex_rgba("#9C6B43"), INK_RGBA, sw))
        leaf = hex_rgba(col or "#5DBB63")
        out.append(static_shape_group("tree_l", circle_poly(*pt(-76, -265), 76 * k, 18), True, leaf, INK_RGBA, sw))
        out.append(static_shape_group("tree_r", circle_poly(*pt(76, -265), 76 * k, 18), True, leaf, INK_RGBA, sw))
        out.append(static_shape_group("tree_top", circle_poly(*pt(0, -325), 112 * k, 20), True, leaf, INK_RGBA, sw))
    elif ptype == "lamp":
        out.append(static_shape_group("lamp_base", circle_poly(*pt(0, -4), 48 * k, 14), True, hex_rgba("#2B2F38"), None))
        out.append(static_shape_group("lamp_pole", [pt(0, 0), pt(0, -390)], False, None, INK_RGBA, sw))
        out.append(static_shape_group("lamp_shade", [pt(-64, -390), pt(64, -390), pt(36, -485), pt(-36, -485)], True, hex_rgba(col or "#FFD84D"), INK_RGBA, sw))
    elif ptype == "ball":
        out.append(static_shape_group("ball", circle_poly(*pt(0, -42), 42 * k, 18), True, hex_rgba(col or "#FFD84D"), INK_RGBA, sw))
    elif ptype == "table":
        out.append(static_shape_group("tbl_legL", [pt(-140, 0), pt(-140, -210)], False, None, INK_RGBA, sw))
        out.append(static_shape_group("tbl_legR", [pt(140, 0), pt(140, -210)], False, None, INK_RGBA, sw))
        out.append(static_shape_group("tbl_top", [pt(-170, -235), pt(170, -235), pt(170, -205), pt(-170, -205)], True, hex_rgba(col or "#D9A066"), INK_RGBA, sw))
    return out


def compile_blueprint(spec: Dict[str, Any], out_dir: str) -> Tuple[str, str]:
    W, H, fps, duration = validate_spec(spec)
    os.makedirs(out_dir, exist_ok=True)

    U, GY, FS, figs, by_id, beats, x_at, pose_at = build_timelines(spec, W, H)
    total_frames = int(round(duration * fps))
    sample_step = 2
    frame_indices = list(range(0, total_frames + 1, sample_step))
    if frame_indices[-1] != total_frames:
        frame_indices.append(total_frames)

    lottie_layers: List[Dict[str, Any]] = []
    ind = 1

    # 1. Props in Lottie (reversed for Bodymovin top-to-bottom draw order)
    prop_shapes: List[Dict[str, Any]] = []
    for pr in optional_list(spec, "props"):
        prop_shapes.extend(build_prop_shapes(pr, W, U, GY))
    if prop_shapes:
        lottie_layers.append(make_layer(ind, "props", total_frames, list(reversed(prop_shapes))))
        ind += 1

    # 2. Articulated Stick Figures in Lottie
    def seg(x: float, y: float, ang_deg: float, length: float) -> Tuple[float, float]:
        r = math.radians(ang_deg)
        return (x + length * math.cos(r), y + length * math.sin(r))

    for f in figs:
        s = FS * f["scale"]
        sw_body = 13.0 * s
        sw_head = 10.5 * s
        sw_face = 6.0 * s
        head_rgba = hex_rgba(f["head"])
        hat_rgba = hex_rgba(f["hatColor"])

        kf_legL, kf_legR, kf_torso, kf_armL, kf_armR = [], [], [], [], []
        kf_head, kf_eyeL, kf_eyeR, kf_mouth, kf_hat, kf_brim = [], [], [], [], [], []

        for fr in frame_indices:
            t = fr / fps
            p = pose_at(f, t)
            fc = p["facing"]
            fx = x_at(f, t) * W + p["dx"] * s * fc
            gy_j = GY - p["jump"] * s

            def to_scr(lx: float, ly: float) -> Tuple[float, float]:
                return (fx + lx * s * fc, gy_j + ly * s)

            hipX, hipY = 0.0, -214.0 - p["lift"]
            lr = math.radians(p["lean"])
            torso_len = 178.0
            neckX = hipX + torso_len * math.sin(lr)
            neckY = hipY - torso_len * math.cos(lr)
            shX = hipX + (torso_len - 26.0) * math.sin(lr)
            shY = hipY - (torso_len - 26.0) * math.cos(lr)

            l1 = seg(hipX, hipY, p["legL"][0], 112.0)
            l2 = seg(l1[0], l1[1], p["legL"][1], 112.0)
            r1 = seg(hipX, hipY, p["legR"][0], 112.0)
            r2 = seg(r1[0], r1[1], p["legR"][1], 112.0)
            al1 = seg(shX, shY, p["armL"][0], 98.0)
            al2 = seg(al1[0], al1[1], p["armL"][1], 92.0)
            ar1 = seg(shX, shY, p["armR"][0], 98.0)
            ar2 = seg(ar1[0], ar1[1], p["armR"][1], 92.0)

            kf_legL.append((fr, [to_scr(hipX, hipY), to_scr(*l1), to_scr(*l2)]))
            kf_legR.append((fr, [to_scr(hipX, hipY), to_scr(*r1), to_scr(*r2)]))
            kf_torso.append((fr, [to_scr(hipX, hipY), to_scr(neckX, neckY)]))
            kf_armL.append((fr, [to_scr(shX, shY), to_scr(*al1), to_scr(*al2)]))
            kf_armR.append((fr, [to_scr(shX, shY), to_scr(*ar1), to_scr(*ar2)]))

            hr = 54.0
            hx = neckX + (hr + 4.0) * math.sin(lr)
            hy = neckY - (hr + 4.0) * math.cos(lr)
            kf_head.append((fr, [to_scr(*pt) for pt in circle_poly(hx, hy, hr, 20)]))

            ox = 12.0 * p["turn"]
            if p["eyes"] == "happy":
                kf_eyeL.append((fr, [to_scr(*pt) for pt in happy_eye_poly(hx - 17.0 + ox, hy - 9.0, 8.5)]))
                kf_eyeR.append((fr, [to_scr(*pt) for pt in happy_eye_poly(hx + 17.0 + ox, hy - 9.0, 8.5)]))
            else:
                er = 9.5 if p["eyes"] == "wide" else 7.0
                kf_eyeL.append((fr, [to_scr(*pt) for pt in circle_poly(hx - 17.0 + ox, hy - 9.0, er, 10)]))
                kf_eyeR.append((fr, [to_scr(*pt) for pt in circle_poly(hx + 17.0 + ox, hy - 9.0, er, 10)]))

            if p["mouth"] == "O":
                kf_mouth.append((fr, [to_scr(*pt) for pt in closed_circle_stroke(hx + ox, hy + 22.0, 12.0, 10)]))
            elif p["mouth"] == "grin":
                kf_mouth.append((fr, [to_scr(*pt) for pt in arc_poly(hx + ox, hy + 12.0, 20.0, 0.05 * math.pi, 0.95 * math.pi, 9)]))
            else:
                kf_mouth.append((fr, [to_scr(*pt) for pt in arc_poly(hx + ox, hy + 14.0, 14.0, 0.15 * math.pi, 0.85 * math.pi, 9)]))

            if f["hat"] == "cap":
                dome = arc_poly(hx, hy - 14.0, hr - 1.0, math.pi * 1.02, math.pi * 1.98, 10)
                kf_hat.append((fr, [to_scr(*pt) for pt in dome]))
                brim = [(hx + 6.0, hy - 22.0), (hx + 66.0, hy - 22.0), (hx + 66.0, hy - 10.0), (hx + 6.0, hy - 10.0)]
                kf_brim.append((fr, [to_scr(*pt) for pt in brim]))
            elif f["hat"] == "hair":
                spiky = []
                for k_i in range(9):
                    ang = math.pi * (1.06 + 0.88 * k_i / 8.0)
                    rr = (hr + 24.0) if (k_i % 2 == 1) else (hr - 2.0)
                    spiky.append((hx + rr * math.cos(ang), hy + rr * math.sin(ang) - 4.0))
                kf_hat.append((fr, [to_scr(*pt) for pt in spiky]))

        fig_shapes = [
            anim_path_group("legL", kf_legL, False, None, INK_RGBA, sw_body),
            anim_path_group("legR", kf_legR, False, None, INK_RGBA, sw_body),
            anim_path_group("torso", kf_torso, False, None, INK_RGBA, sw_body),
            anim_path_group("armL", kf_armL, False, None, INK_RGBA, sw_body),
            anim_path_group("armR", kf_armR, False, None, INK_RGBA, sw_body),
            anim_path_group("head", kf_head, True, head_rgba, INK_RGBA, sw_head),
            anim_path_group("eyeL", kf_eyeL, True, INK_RGBA, None),
            anim_path_group("eyeR", kf_eyeR, True, INK_RGBA, None),
            anim_path_group("mouth", kf_mouth, False, None, INK_RGBA, sw_face),
        ]
        if f["hat"] == "cap":
            fig_shapes.append(anim_path_group("cap_dome", kf_hat, True, hat_rgba, INK_RGBA, 7.5 * s))
            fig_shapes.append(anim_path_group("cap_brim", kf_brim, True, hat_rgba, INK_RGBA, 7.5 * s))
        elif f["hat"] == "hair":
            fig_shapes.append(anim_path_group("hair", kf_hat, True, hat_rgba, None))

        lottie_layers.append(make_layer(ind, f"fig_{f['id']}", total_frames, list(reversed(fig_shapes))))
        ind += 1

    # 3. Dotted Arrows in Lottie (clamped strictly to [0, total_frames] with ip < op)
    for a_idx, a in enumerate(optional_list(spec, "arrows")):
        t0 = float(a.get("at", 0.0))
        if t0 >= duration:
            continue
        t1 = t0 + max(0.2, float(a.get("for", 0.5)))
        t_out = min(duration, t1 + float(a.get("hold", 0.9)))
        ip_f = int(round(t0 * fps))
        op_f = min(total_frames, int(round(t_out * fps)))
        if op_f <= ip_f:
            continue
        f0, f1 = by_id[str(a["from"])], by_id[str(a["to"])]
        col = hex_rgba(str(a.get("color") or "#FF6B6B"))
        x0 = x_at(f0, t0) * W
        x1 = x_at(f1, t0) * W
        y0 = GY - 445.0 * FS * f0["scale"]
        y1 = GY - 445.0 * FS * f1["scale"]
        cx = 0.5 * (x0 + x1)
        cy = min(y0, y1) - 110.0 * U
        dot_shapes = []
        for k_i in range(1, 9):
            u = k_i / 9.0
            px = (1 - u) ** 2 * x0 + 2 * (1 - u) * u * cx + u ** 2 * x1
            py = (1 - u) ** 2 * y0 + 2 * (1 - u) * u * cy + u ** 2 * y1
            dot_shapes.append(static_shape_group(f"dot_{k_i}", circle_poly(px, py, 8.5 * U, 10), True, col, None))
        lottie_layers.append(make_layer(ind, f"arrow_{a_idx}", op_f, dot_shapes, ip=ip_f))
        ind += 1

    lottie_layers.reverse()

    lottie_doc = {
        "v": "5.9.6", "fr": fps, "ip": 0, "op": total_frames, "w": W, "h": H,
        "nm": "StickFigureBlueprint", "ddd": 0, "assets": [], "layers": lottie_layers,
    }
    lottie_str = json.dumps(lottie_doc, allow_nan=False)
    lottie_path = os.path.join(out_dir, "assets_lottie.json")
    with open(lottie_path, "w", encoding="utf-8") as f_out:
        f_out.write(lottie_str)

    # ---------------- Editable rustren Schema 1.2 Scene ----------------
    scene_kind = str(spec.get("scene", "night")).lower()
    is_night = scene_kind == "night"
    gy_i = int(GY)
    ground_h = max(0, H - gy_i)
    bg_layers: List[Dict[str, Any]] = []

    if scene_kind == "night":
        bg_layers.append({
            "type": "rect", "position": "absolute", "x": 0, "y": 0, "width": W, "height": gy_i,
            "color": "#0E1A3A", "gradient": {"type": "linear", "from": "#0E1A3A", "to": "#2B3D6B"},
        })
        rng = random.Random(5)
        for _ in range(42):
            sx = round(rng.random() * W, 1)
            sy = round(rng.random() * GY * 0.88, 1)
            sr = round((2.0 + rng.random() * 2.5) * U, 1)
            bg_layers.append({"type": "circle", "position": "absolute", "cx": sx, "cy": sy, "r": sr, "color": "#FFFFFF", "opacity": 0.78})
        bg_layers.append({"type": "circle", "position": "absolute", "cx": round(W * 0.80), "cy": round(H * 0.36), "r": round(68 * U), "color": "#FFF4C7"})
        bg_layers.append({"type": "circle", "position": "absolute", "cx": round(W * 0.80 + 32 * U), "cy": round(H * 0.345), "r": round(60 * U), "color": "#16254A"})
        if ground_h > 0:
            bg_layers.append({"type": "rect", "position": "absolute", "x": 0, "y": gy_i, "width": W, "height": ground_h, "color": "#1B2747"})
        bg_layers.append({"type": "rect", "position": "absolute", "x": 0, "y": max(0, gy_i - 4), "width": W, "height": 9, "color": "#0B0F17"})
    elif scene_kind == "street":
        bg_layers.append({"type": "rect", "position": "absolute", "x": 0, "y": 0, "width": W, "height": gy_i, "color": "#8FD3FF", "gradient": {"type": "linear", "from": "#8FD3FF", "to": "#DDF3FF"}})
        sidewalk_h = min(int(round(58 * U)), ground_h)
        road_h = max(0, ground_h - sidewalk_h)
        if sidewalk_h > 0:
            bg_layers.append({"type": "rect", "position": "absolute", "x": 0, "y": gy_i, "width": W, "height": sidewalk_h, "color": "#C9CED8"})
        if road_h > 0:
            bg_layers.append({"type": "rect", "position": "absolute", "x": 0, "y": gy_i + sidewalk_h, "width": W, "height": road_h, "color": "#5B6270"})
    elif scene_kind == "room":
        bg_layers.append({"type": "rect", "position": "absolute", "x": 0, "y": 0, "width": W, "height": gy_i, "color": "#F6E7D4"})
        if ground_h > 0:
            bg_layers.append({"type": "rect", "position": "absolute", "x": 0, "y": gy_i, "width": W, "height": ground_h, "color": "#C9946A"})
    else:
        bg_col = str(spec.get("background") or "#FFE9C7")
        bg_layers.append({"type": "rect", "position": "absolute", "x": 0, "y": 0, "width": W, "height": H, "color": bg_col})
        if ground_h > 0:
            bg_layers.append({"type": "rect", "position": "absolute", "x": 0, "y": gy_i, "width": W, "height": ground_h, "color": "#000000", "opacity": 0.06})

    is_dark_bg = is_night
    canvas_bg = "#0E1A3A" if is_night else "#FFFFFF"
    if scene_kind == "plain":
        canvas_bg = bg_col
        br, bg_g, bb, _ = hex_rgba(bg_col)
        is_dark_bg = (0.2126 * br + 0.7152 * bg_g + 0.0722 * bb) < 0.42

    txt_col = "#FFFFFF" if is_dark_bg else "#1B1B1F"
    label_col = txt_col
    ans_col = "#A8D8FF" if is_dark_bg else "#1D4E7A"
    title_text = str(spec.get("title") or "").strip()
    answer_text = str(spec.get("answer") or "").replace("|", "\n").strip()
    raw_ans_at = spec.get("answerAt")
    ans_at = min(duration, float(min(1.1, duration * 0.22) if raw_ans_at is None else raw_ans_at))

    hud_layers: List[Dict[str, Any]] = []
    cur_y = int(H * 0.155) if (H >= W * 1.2) else int(H * 0.09)
    if title_text:
        t_size = max(16, int(74 * U))
        for li, line in enumerate(split_wrap(title_text, 18)):
            hud_layers.append({
                "name": f"title_{li}", "type": "text", "position": "absolute",
                "content": line, "x": int(W * 0.05), "y": cur_y, "max_width": int(W * 0.90),
                "font_size": t_size, "font_weight": "bold", "color": txt_col, "text_align": "center",
                "animations": [{"property": "opacity", "from": 0.0, "to": 1.0, "start_sec": 0.0, "end_sec": min(duration, 0.35), "easing": "ease_out_quad"}],
            })
            cur_y += int(t_size * 1.18)
    if answer_text and ans_at < duration:
        cur_y += int(18 * U)
        a_size = max(14, int(42 * U))
        for li, line in enumerate(split_wrap(answer_text, 30)):
            hud_layers.append({
                "name": f"answer_{li}", "type": "text", "position": "absolute",
                "content": line, "x": int(W * 0.06), "y": cur_y, "max_width": int(W * 0.88),
                "font_size": a_size, "font_weight": "bold", "color": ans_col, "text_align": "center",
                "opacity": 0.0,
                "animations": [{"property": "opacity", "from": 0.0, "to": 1.0, "start_sec": ans_at, "end_sec": min(duration, ans_at + 0.35), "easing": "ease_out_quad"}],
            })
            cur_y += int(a_size * 1.22)
    text_bottom = cur_y + int(16 * U)

    # Name tags following each figure smoothly (ground-contrast-safe color)
    for f in figs:
        if not f.get("label"):
            continue
        tag_anims = []
        for s0, e0, x0, x1 in f["moves"]:
            if s0 >= duration:
                continue
            tag_anims.append({"property": "x", "from": round(x0 * W - 90), "to": round(x1 * W - 90), "start_sec": s0, "end_sec": min(duration, e0), "easing": "ease_in_out"})
        hud_layers.append({
            "name": f"label_{f['id']}", "type": "text", "position": "absolute",
            "content": str(f["label"]), "x": round(f["x0"] * W - 90), "y": (int(GY + 10 * U) if scene_kind == "street" else min(H - max(24, int(46 * U)), int(GY + 54 * U))), "max_width": 180,
            "font_size": max(14, int(38 * U)), "font_weight": "bold", "color": label_col, "text_align": "center",
            "animations": tag_anims,
        })

    # Collision-aware multi-line speech bubbles ("say")
    placed_bubbles: List[Tuple[float, float, float, float, float, float]] = []
    for idx, b in enumerate(beats):
        say_txt = b.get("say")
        if not say_txt or b["s"] >= duration:
            continue
        s_start_r = round(b["s"], 3)
        s_end_r = round(min(duration, duration if b["hold"] else (b["s"] + b["d0"])), 3)
        if s_end_r <= s_start_r:
            continue
        s_start, s_end = s_start_r, s_end_r
        f = by_id[b["who"]]
        t_mid = s_start + min(0.5, (s_end - s_start) * 0.5)
        fx = x_at(f, t_mid) * W
        b_font = max(14, int(34 * U))
        lines = split_wrap(str(say_txt), 18)
        longest = max((len(ln) for ln in lines), default=1)
        bw = clamp(longest * (b_font * 0.64) + 64 * U, 180 * U, min(W - 48.0, 440 * U))
        line_h = b_font * 1.24
        pad_y = max(14.0, 20.0 * U)
        bh = len(lines) * line_h + pad_y * 2.0
        bx = clamp(fx - bw * 0.5, 24.0, max(24.0, W - bw - 24.0))
        head_top = GY - 510.0 * FS * f["scale"]
        by = clamp(head_top - bh - 34 * U, text_bottom, max(text_bottom, GY - bh - 20 * U))

        # Avoid overlapping any already-placed simultaneous bubble
        margin = max(10.0, 14.0 * U)
        for _ in range(6):
            collided = False
            for ps, pe, px, py, pw, ph in placed_bubbles:
                if s_start < pe and s_end > ps:
                    x_ov = (bx < px + pw + margin) and (bx + bw + margin > px)
                    y_ov = (by < py + ph + margin) and (by + bh + margin > py)
                    if x_ov and y_ov:
                        up_y = py - bh - margin
                        down_y = py + ph + margin
                        if up_y >= text_bottom:
                            by = up_y
                        elif down_y <= H - bh - 12.0:
                            by = down_y
                        elif px + pw + margin <= W - bw - 12.0:
                            bx = px + pw + margin
                        else:
                            bx = max(12.0, px - bw - margin)
                        collided = True
                        break
            if not collided:
                break
        placed_bubbles.append((s_start, s_end, bx, by, bw, bh))

        bubble_children = []
        for li, line in enumerate(lines):
            bubble_children.append({
                "type": "text", "position": "absolute",
                "content": line, "x": 14, "y": round(pad_y + li * line_h), "max_width": round(bw - 28),
                "font_size": b_font, "font_weight": "bold", "color": "#1B1B1F", "text_align": "center",
            })

        hud_layers.append({
            "name": f"bubble_{idx}", "type": "container", "position": "absolute",
            "x": round(bx), "y": round(by), "width": round(bw), "height": round(bh),
            "radius": 28, "background": "#FFFFFF", "border_width": 5, "border_color": "#1B1B1F",
            "start_sec": round(s_start, 3), "end_sec": round(s_end, 3),
            "animations": [
                {"property": "opacity", "from": 0.0, "to": 1.0, "start_sec": round(s_start, 3), "end_sec": round(min(s_end, s_start + 0.18), 3), "easing": "ease_out_quad"},
            ],
            "children": bubble_children,
        })

    scene_doc = {
        "schema_version": "1.2",
        "canvas": {"width": W, "height": H, "fps": fps, "duration_secs": duration, "background": canvas_bg},
        "layers": [
            *bg_layers,
            {"name": "stick_figures_lottie", "type": "lottie", "position": "absolute", "src": "assets_lottie.json", "x": 0, "y": 0, "width": W, "height": H, "speed": 1.0},
            *hud_layers,
        ],
    }
    scene_path = os.path.join(out_dir, "scene.json")
    with open(scene_path, "w", encoding="utf-8") as f_out:
        json.dump(scene_doc, f_out, indent=2, ensure_ascii=False, allow_nan=False)

    return lottie_path, scene_path


def main():
    ap = argparse.ArgumentParser(description="Compile semantic stick-figure spec JSON into Bodymovin Lottie + rustren Schema 1.2 scene.json")
    ap.add_argument("spec", help="Path to semantic *.spec.json")
    ap.add_argument("--out-dir", default="out_stick", help="Output directory for assets_lottie.json and scene.json")
    args = ap.parse_args()
    with open(args.spec, encoding="utf-8") as f:
        spec = json.load(f)
    lottie_p, scene_p = compile_blueprint(spec, args.out_dir)
    print(f"OK: {lottie_p} ({os.path.getsize(lottie_p)/1024:.1f} KB)")
    print(f"OK: {scene_p} ({os.path.getsize(scene_p)/1024:.1f} KB)")


if __name__ == "__main__":
    main()
