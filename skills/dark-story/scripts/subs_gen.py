#!/usr/bin/env python3
"""Data-driven Dark-Story Subtitle Compiler & Offline Overflow Checker for rustren (Schema 1.2).

Zero external dependencies (Python 3.9+ stdlib only — Termux & VPS ready).

Features:
  - Compiles `subs.json` into rustren Schema 1.2 text layers (with optional translucent pill).
  - Enforces bottom-center safe-zone (`anchor: "bottom_center"`, `text_align: "center"`,
    `max_width`, and `9:16` vertical safe band `[0.15*H, 0.78*H]`) for 0 lint warnings.
  - Validates monotonic non-overlapping cues, `end <= duration`, and offline line-wrap
    overflow using a conservative character-width heuristic (`0.56 * font_size` with 0.94
    safety factor — spot-check exact TrueType wrapping via `qa_shot.py` or `rustren layout`).
  - Idempotent `--inject scene.json`: replaces prior layers prefixed with `dark_story_sub_`.
"""

from __future__ import annotations

import argparse
import json
import sys
from pathlib import Path
from typing import Any, Dict, List, Optional, Tuple

SUB_LAYER_PREFIX = "dark_story_sub_"

# Conservative average glyph width relative to font_size for proportional sans-serif fonts.
# Wide chars (W/M/@) get extra weight; narrow chars (i/l/I/1/./,) get less.
CHAR_WIDTH_RATIO_DEFAULT = 0.56
SAFETY_MARGIN = 0.94


def estimate_text_width(text: str, font_size: float) -> float:
    total = 0.0
    for ch in text:
        if ch in "ilI1.,;:'|! ":
            total += 0.34
        elif ch in "MWmw@#%&":
            total += 0.84
        elif ch.isupper():
            total += 0.66
        else:
            total += CHAR_WIDTH_RATIO_DEFAULT
    return total * font_size


def wrap_and_check_cue(
    text: str,
    font_size: float,
    max_width: float,
    max_lines: int,
) -> Tuple[List[str], Optional[str]]:
    """Simulate greedy word-wrap and return (lines, error_reason_if_overflow)."""
    effective_w = max_width * SAFETY_MARGIN
    lines: List[str] = []
    for raw_para in text.replace("\\n", "\n").split("\n"):
        words = raw_para.split()
        if not words:
            continue
        cur = ""
        for word in words:
            if estimate_text_width(word, font_size) > effective_w:
                return lines, (
                    f"single word {word!r} exceeds max_width={max_width:.0f}px "
                    f"at font_size={font_size:.0f}px"
                )
            cand = f"{cur} {word}".strip()
            if cur and estimate_text_width(cand, font_size) > effective_w:
                lines.append(cur)
                cur = word
            else:
                cur = cand
        if cur:
            lines.append(cur)

    if len(lines) > max_lines:
        return lines, (
            f"wraps to {len(lines)} lines (max {max_lines}) at max_width={max_width:.0f}px, "
            f"font_size={font_size:.0f}px"
        )
    return lines, None


def validate_and_build_subtitles(
    subs_spec: Dict[str, Any],
    width: int,
    height: int,
    duration_secs: Optional[float] = None,
) -> Tuple[List[Dict[str, Any]], List[str]]:
    """Validate all cues and build Schema 1.2 subtitle layers. Returns (layers, errors)."""
    errors: List[str] = []
    cues = subs_spec.get("cues")
    if not isinstance(cues, list):
        return [], ["subs.json must contain a 'cues' array"]

    style = subs_spec.get("style") or {}
    is_portrait = height > width
    default_font = 32.0 if not is_portrait else 34.0
    font_size = float(style.get("font_size", default_font))
    color = str(style.get("color", "#F0ECE4"))
    max_width = float(style.get("max_width", round(width * (0.82 if is_portrait else 0.72), 1)))
    max_lines = int(style.get("max_lines", 2))
    fade_secs = max(0.0, float(style.get("fade_secs", 0.15)))
    use_pill = bool(style.get("pill", True))
    pill_color = str(style.get("pill_color", "#0D0906"))
    pill_opacity = float(style.get("pill_opacity", 0.60))

    # Safe-zone y placement: for 9:16 keep raw y strictly inside [0.15*H, 0.78*H]
    if is_portrait:
        raw_y = float(style.get("y", round(height * 0.74, 1)))
        y_min = height * 0.15 + 2.0
        y_max = height * 0.78 - 2.0
        if raw_y < y_min or raw_y > y_max:
            errors.append(
                f"style.y ({raw_y:.1f}) is outside 9:16 SAFE_ZONE_9_16 [{y_min:.1f}..{y_max:.1f}]"
            )
    else:
        raw_y = float(style.get("y", round(height * 0.90, 1)))

    layers: List[Dict[str, Any]] = []
    prev_end = -1.0

    for idx, cue in enumerate(cues):
        if not isinstance(cue, dict):
            errors.append(f"cue[{idx}] must be an object")
            continue
        start = float(cue.get("start", -1.0))
        end = float(cue.get("end", -1.0))
        text = str(cue.get("text", "")).strip()

        if start < 0.0:
            errors.append(f"cue[{idx}] start ({start:.3f}s) must be >= 0")
        if end <= start:
            errors.append(f"cue[{idx}] end ({end:.3f}s) must be > start ({start:.3f}s)")
        if idx > 0 and start < prev_end - 1e-3:
            errors.append(
                f"cue[{idx}] overlaps previous cue: start={start:.3f}s < prev_end={prev_end:.3f}s"
            )
        if duration_secs is not None and end > duration_secs + 1e-3:
            errors.append(
                f"cue[{idx}] end ({end:.3f}s) exceeds canvas.duration_secs ({duration_secs:.3f}s)"
            )
        if not text:
            errors.append(f"cue[{idx}] has empty text")
            prev_end = max(prev_end, end)
            continue

        lines, overflow_err = wrap_and_check_cue(text, font_size, max_width, max_lines)
        if overflow_err:
            errors.append(f"cue[{idx}] overflow: {overflow_err} | text={text!r}")

        prev_end = max(prev_end, end)
        if errors:
            continue

        cue_dur = end - start
        eff_fade = min(fade_secs, cue_dur * 0.35)
        anims: List[Dict[str, Any]] = []
        if eff_fade > 0.01:
            anims.append(
                {
                    "property": "opacity",
                    "from": 0.0,
                    "to": 1.0,
                    "start_sec": round(start, 3),
                    "end_sec": round(start + eff_fade, 3),
                    "easing": "ease_out",
                }
            )
            anims.append(
                {
                    "property": "opacity",
                    "from": 1.0,
                    "to": 0.0,
                    "start_sec": round(end - eff_fade, 3),
                    "end_sec": round(end, 3),
                    "easing": "ease_in",
                }
            )

        if use_pill:
            longest_line_w = max(estimate_text_width(ln, font_size) for ln in lines)
            pill_w = min(max_width + 48.0, longest_line_w + 56.0)
            pill_h = len(lines) * (font_size * 1.35) + 22.0
            pill_anims = [
                {
                    **a,
                    "from": round(a["from"] * pill_opacity, 3),
                    "to": round(a["to"] * pill_opacity, 3),
                }
                for a in anims
            ]
            pill_layer: Dict[str, Any] = {
                "type": "rect",
                "name": f"{SUB_LAYER_PREFIX}bg_{idx:03d}",
                "x": round(width * 0.5 - pill_w * 0.5, 1),
                "y": round(raw_y - pill_h + 6.0, 1),
                "width": round(pill_w, 1),
                "height": round(pill_h, 1),
                "radius": 10.0,
                "color": pill_color,
                "opacity": round(pill_opacity, 3),
                "start_sec": round(start, 3),
                "end_sec": round(end, 3),
            }
            if pill_anims:
                pill_layer["animations"] = pill_anims
            layers.append(pill_layer)

        text_layer: Dict[str, Any] = {
            "type": "text",
            "name": f"{SUB_LAYER_PREFIX}{idx:03d}",
            "content": "\n".join(lines),
            "x": round(width * 0.5, 1),
            "y": round(raw_y, 1),
            "font_size": round(font_size, 1),
            "color": color,
            "anchor": "bottom_center",
            "text_align": "center",
            "max_width": round(max_width, 1),
            "start_sec": round(start, 3),
            "end_sec": round(end, 3),
        }
        if anims:
            text_layer["animations"] = anims
        layers.append(text_layer)

    return layers, errors


def inject_subtitles(scene_path: Path, sub_layers: List[Dict[str, Any]]) -> int:
    scene = json.loads(scene_path.read_text(encoding="utf-8"))
    existing = scene.get("layers") or []
    kept = [
        layer
        for layer in existing
        if not str(layer.get("name", "")).startswith(SUB_LAYER_PREFIX)
    ]
    scene["layers"] = kept + sub_layers
    scene_path.write_text(json.dumps(scene, indent=2), encoding="utf-8")
    return len(scene["layers"])


def main() -> int:
    parser = argparse.ArgumentParser(
        description="Validate subs.json for overflow/overlap and compile/inject Schema 1.2 subtitle layers"
    )
    parser.add_argument("subs_json", help="Path to *.subs.json")
    parser.add_argument("--inject", help="Target scene.json to idempotently inject subtitle layers into")
    parser.add_argument("--out", "-o", help="Optional output path for standalone subtitle layers JSON")
    parser.add_argument("--width", type=int, default=1920, help="Canvas width (overridden by --inject)")
    parser.add_argument("--height", type=int, default=1080, help="Canvas height (overridden by --inject)")
    parser.add_argument("--duration", type=float, default=None, help="Canvas duration (overridden by --inject)")
    parser.add_argument("--check-only", action="store_true", help="Validate only without writing files")
    args = parser.parse_args()

    subs_spec = json.loads(Path(args.subs_json).read_text(encoding="utf-8"))
    width, height, duration = args.width, args.height, args.duration

    if args.inject:
        scene_doc = json.loads(Path(args.inject).read_text(encoding="utf-8"))
        canvas = scene_doc.get("canvas") or {}
        width = int(canvas.get("width", width))
        height = int(canvas.get("height", height))
        duration = float(canvas.get("duration_secs")) if "duration_secs" in canvas else duration

    sub_layers, errors = validate_and_build_subtitles(subs_spec, width, height, duration)
    if errors:
        print(f"dark-story subs_gen: FAILED ({len(errors)} error(s)):", file=sys.stderr)
        for err in errors:
            print(f"  - {err}", file=sys.stderr)
        return 1

    cue_count = len(subs_spec.get("cues") or [])
    if args.check_only:
        print(f"dark-story subs_gen: OK ({cue_count} cue(s) validated for {width}x{height})")
        return 0

    if args.inject:
        total_layers = inject_subtitles(Path(args.inject), sub_layers)
        print(
            f"dark-story subs_gen: injected {len(sub_layers)} layer(s) for {cue_count} cue(s) "
            f"into {args.inject} (total root layers: {total_layers})"
        )
    elif args.out:
        Path(args.out).write_text(json.dumps(sub_layers, indent=2), encoding="utf-8")
        print(f"dark-story subs_gen: wrote {len(sub_layers)} layer(s) -> {args.out}")
    else:
        print(json.dumps(sub_layers, indent=2))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
