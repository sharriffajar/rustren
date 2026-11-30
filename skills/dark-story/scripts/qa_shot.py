#!/usr/bin/env python3
"""Zero-Dependency Pre-Render Visual QA & Native Contact-Sheet Runner for Dark-Story (rustren).

Python 3.9+ stdlib ONLY (no ffmpeg, no Pillow, no numpy — 100% Termux & VPS ready).

Workflow:
  1. Resolves `rustren` binary (`--rustren-bin` / `RUSTREN_BIN` / `$PATH` / `./target/release/rustren`).
  2. Runs `rustren validate --error-format json` on `scene.json`.
  3. Renders a native multi-timestamp contact sheet via `rustren snapshot --sheet --cols`.
  4. Renders individual timestamp PNGs and decodes 8-bit RGB/RGBA PNGs in pure Python
     (`zlib` + `struct`) to compute `mean_luma_0_255`, `shadow_pixel_ratio` (`luma < 40`),
     and `dynamic_contrast_p95_p05` against `references/style_metrics.json`.
  5. Writes machine-readable `qa_report.json` and prints a concise summary.
"""

from __future__ import annotations

import argparse
import json
import os
import shutil
import struct
import subprocess
import sys
import wave
import zlib
from pathlib import Path
from typing import Any, Dict, List, Optional, Tuple

DEFAULT_THRESHOLDS = {
    "mean_luma_min": 68.0,
    "mean_luma_max": 77.0,
    "shadow_ratio_min": 0.35,
    "shadow_ratio_max": 0.42,
    "contrast_min": 140.0,
}


def resolve_rustren_bin(explicit: Optional[str]) -> str:
    candidates: List[str] = []
    if explicit:
        candidates.append(explicit)
    env_bin = os.environ.get("RUSTREN_BIN")
    if env_bin:
        candidates.append(env_bin)
    which_bin = shutil.which("rustren")
    if which_bin:
        candidates.append(which_bin)
    # Check relative to cwd and relative to repo root (skills/dark-story/scripts/qa_shot.py)
    script_repo_root = Path(__file__).resolve().parents[3]
    for root in (Path.cwd(), script_repo_root):
        candidates.append(str(root / "target" / "release" / "rustren"))
        candidates.append(str(root / "target" / "debug" / "rustren"))

    for cand in candidates:
        if cand and os.path.isfile(cand) and os.access(cand, os.X_OK):
            return cand
    raise FileNotFoundError(
        "Could not locate `rustren` binary. Pass --rustren-bin or set RUSTREN_BIN."
    )


def load_thresholds(metrics_path: Optional[Path]) -> Dict[str, float]:
    th = dict(DEFAULT_THRESHOLDS)
    candidate = metrics_path or (Path(__file__).resolve().parents[1] / "references" / "style_metrics.json")
    if candidate.is_file():
        try:
            data = json.loads(candidate.read_text(encoding="utf-8"))
            rng = data.get("unified_blueprint_ranges", {})
            if "mean_luma_0_255" in rng:
                th["mean_luma_min"] = float(rng["mean_luma_0_255"]["min"])
                th["mean_luma_max"] = float(rng["mean_luma_0_255"]["max"])
            if "shadow_pixel_ratio" in rng:
                th["shadow_ratio_min"] = float(rng["shadow_pixel_ratio"]["min"])
                th["shadow_ratio_max"] = float(rng["shadow_pixel_ratio"]["max"])
        except Exception:
            pass
    return th


def _paeth(a: int, b: int, c: int) -> int:
    p = a + b - c
    pa = abs(p - a)
    pb = abs(p - b)
    pc = abs(p - c)
    if pa <= pb and pa <= pc:
        return a
    if pb <= pc:
        return b
    return c


def measure_png_luma(png_path: Path, sample_stride: int = 4) -> Dict[str, float]:
    """Pure-stdlib 8-bit RGB/RGBA PNG decoder + luminance/shadow analyzer."""
    data = png_path.read_bytes()
    if data[:8] != b"\x89PNG\r\n\x1a\n":
        raise ValueError(f"Not a valid PNG file: {png_path}")

    pos = 8
    width = height = bit_depth = color_type = interlace = 0
    idat_chunks: List[bytes] = []

    while pos < len(data):
        length = struct.unpack(">I", data[pos : pos + 4])[0]
        ctype = data[pos + 4 : pos + 8]
        chunk_data = data[pos + 8 : pos + 8 + length]
        pos += 12 + length
        if ctype == b"IHDR":
            width, height, bit_depth, color_type, _, _, interlace = struct.unpack(
                ">IIBBBBB", chunk_data
            )
        elif ctype == b"IDAT":
            idat_chunks.append(chunk_data)
        elif ctype == b"IEND":
            break

    if bit_depth != 8 or color_type not in (2, 6) or interlace != 0:
        raise ValueError(
            f"Unsupported PNG format in {png_path} "
            f"(bit_depth={bit_depth}, color_type={color_type}, interlace={interlace})"
        )

    bpp = 3 if color_type == 2 else 4
    row_bytes = width * bpp
    raw = zlib.decompress(b"".join(idat_chunks))

    prev_row = bytearray(row_bytes)
    hist = [0] * 256
    total_samples = 0
    luma_sum = 0.0
    shadow_count = 0

    stride_y = max(1, sample_stride)
    stride_x = max(1, sample_stride)

    offset = 0
    for y in range(height):
        filt = raw[offset]
        offset += 1
        cur = bytearray(raw[offset : offset + row_bytes])
        offset += row_bytes

        if filt == 1:  # Sub
            for i in range(bpp, row_bytes):
                cur[i] = (cur[i] + cur[i - bpp]) & 0xFF
        elif filt == 2:  # Up
            for i in range(row_bytes):
                cur[i] = (cur[i] + prev_row[i]) & 0xFF
        elif filt == 3:  # Average
            for i in range(row_bytes):
                left = cur[i - bpp] if i >= bpp else 0
                cur[i] = (cur[i] + ((left + prev_row[i]) >> 1)) & 0xFF
        elif filt == 4:  # Paeth
            for i in range(row_bytes):
                left = cur[i - bpp] if i >= bpp else 0
                up = prev_row[i]
                up_left = prev_row[i - bpp] if i >= bpp else 0
                cur[i] = (cur[i] + _paeth(left, up, up_left)) & 0xFF
        elif filt != 0:
            raise ValueError(f"Unknown PNG filter {filt} on row {y}")

        if y % stride_y == 0:
            for x in range(0, width, stride_x):
                px = x * bpp
                r, g, b = cur[px], cur[px + 1], cur[px + 2]
                luma = 0.299 * r + 0.587 * g + 0.114 * b
                l_int = int(round(luma))
                if l_int > 255:
                    l_int = 255
                hist[l_int] += 1
                luma_sum += luma
                if luma < 40.0:
                    shadow_count += 1
                total_samples += 1

        prev_row = cur

    mean_luma = luma_sum / max(1, total_samples)
    shadow_ratio = shadow_count / max(1, total_samples)

    # p05 and p95 from histogram
    p05_target = int(total_samples * 0.05)
    p95_target = int(total_samples * 0.95)
    acc = 0
    p05 = 0
    p95 = 255
    found_p05 = False
    for val, cnt in enumerate(hist):
        acc += cnt
        if not found_p05 and acc >= p05_target:
            p05 = val
            found_p05 = True
        if acc >= p95_target:
            p95 = val
            break

    return {
        "width": float(width),
        "height": float(height),
        "mean_luma_0_255": round(mean_luma, 2),
        "shadow_pixel_ratio": round(shadow_ratio, 4),
        "dynamic_contrast_p95_p05": round(float(p95 - p05), 1),
    }


def probe_audio_sample_rate(audio_path: Path) -> Optional[int]:
    """Zero-dep WAV sample-rate check via stdlib `wave`, with optional `ffprobe` for compressed audio."""
    if not audio_path.is_file():
        return None
    if audio_path.suffix.lower() == ".wav":
        try:
            with wave.open(str(audio_path), "rb") as wf:
                return int(wf.getframerate())
        except Exception:
            return None
    ffprobe_bin = shutil.which("ffprobe")
    if not ffprobe_bin:
        return None
    try:
        proc = subprocess.run(
            [
                ffprobe_bin,
                "-v",
                "error",
                "-select_streams",
                "a:0",
                "-show_entries",
                "stream=sample_rate",
                "-of",
                "default=noprint_wrappers=1:nokey=1",
                str(audio_path),
            ],
            capture_output=True,
            text=True,
            timeout=15,
        )
        if proc.returncode == 0 and proc.stdout.strip():
            return int(proc.stdout.strip().splitlines()[0])
    except Exception:
        pass
    return None


def check_audio_sample_rates(scene_doc: Dict[str, Any], scene_dir: Path, target_hz: int = 48000) -> List[str]:
    """Return advisories if audio tracks have <48 kHz or mismatched sample rates."""
    rates: List[Tuple[str, int]] = []
    for tr in scene_doc.get("audio") or []:
        src = str(tr.get("src", "")).strip()
        if not src:
            continue
        p = Path(src)
        if not p.is_absolute():
            p = (scene_dir / p) if (scene_dir / p).is_file() else p
        sr = probe_audio_sample_rate(p)
        if sr is not None:
            rates.append((src, sr))
    advisories: List[str] = []
    for src, sr in rates:
        if sr < target_hz:
            advisories.append(f"audio {src!r} sample_rate={sr}Hz (< {target_hz}Hz recommended)")
    unique_rates = {sr for _, sr in rates}
    if len(unique_rates) > 1:
        advisories.append(f"mismatched audio sample rates across tracks: {sorted(unique_rates)}Hz (standardize on {target_hz}Hz)")
    return advisories


def run_qa(
    scene_path: Path,
    out_dir: Path,
    rustren_bin: str,
    times: Optional[List[float]],
    cols: int,
    thresholds: Dict[str, float],
) -> Dict[str, Any]:
    scene_doc = json.loads(scene_path.read_text(encoding="utf-8"))
    duration = float((scene_doc.get("canvas") or {}).get("duration_secs", 5.0))

    if not times:
        count = 6
        times = [round(duration * (i + 0.5) / count, 2) for i in range(count)]
    times = [round(max(0.0, min(t, max(0.0, duration - 0.02))), 3) for t in times]

    out_dir.mkdir(parents=True, exist_ok=True)

    # 1. Run `rustren validate --error-format json`
    val_proc = subprocess.run(
        [rustren_bin, "validate", "--error-format", "json", str(scene_path)],
        capture_output=True,
        text=True,
    )
    validate_ok = val_proc.returncode == 0
    validate_warnings: List[Any] = []
    validate_raw = (val_proc.stdout or val_proc.stderr).strip()
    try:
        parsed_val = json.loads(val_proc.stdout)
        validate_warnings = parsed_val.get("warnings") or []
    except Exception:
        pass

    # 2. Render native contact sheet (`rustren snapshot --sheet --cols`)
    sheet_path = out_dir / "contact_sheet.png"
    t_csv = ",".join(f"{t:.3f}" for t in times)
    sheet_proc = subprocess.run(
        [
            rustren_bin,
            "snapshot",
            str(scene_path),
            "-t",
            t_csv,
            "--sheet",
            "--cols",
            str(cols),
            "-o",
            str(sheet_path),
        ],
        capture_output=True,
        text=True,
    )
    sheet_ok = sheet_proc.returncode == 0 and sheet_path.is_file()

    # 3. Render individual timestamp PNGs and measure luma/shadow metrics in pure stdlib
    frames_dir = out_dir / "frames"
    frames_dir.mkdir(parents=True, exist_ok=True)
    frame_reports: List[Dict[str, Any]] = []

    for idx, t in enumerate(times):
        fpath = frames_dir / f"t_{idx:02d}_{t:.2f}s.png"
        snap_proc = subprocess.run(
            [rustren_bin, "snapshot", str(scene_path), "-t", f"{t:.3f}", "-o", str(fpath)],
            capture_output=True,
            text=True,
        )
        if snap_proc.returncode != 0 or not fpath.is_file():
            frame_reports.append(
                {
                    "t": t,
                    "path": str(fpath),
                    "error": (snap_proc.stderr or snap_proc.stdout).strip(),
                }
            )
            continue
        metrics = measure_png_luma(fpath)
        frame_reports.append({"t": t, "path": str(fpath), **metrics})

    valid_frames = [f for f in frame_reports if "mean_luma_0_255" in f]
    avg_luma = (
        round(sum(f["mean_luma_0_255"] for f in valid_frames) / len(valid_frames), 2)
        if valid_frames
        else 0.0
    )
    avg_shadow = (
        round(sum(f["shadow_pixel_ratio"] for f in valid_frames) / len(valid_frames), 4)
        if valid_frames
        else 0.0
    )
    avg_contrast = (
        round(sum(f["dynamic_contrast_p95_p05"] for f in valid_frames) / len(valid_frames), 1)
        if valid_frames
        else 0.0
    )

    advisories: List[str] = check_audio_sample_rates(scene_doc, scene_path.parent)
    if avg_luma < thresholds["mean_luma_min"] or avg_luma > thresholds["mean_luma_max"]:
        advisories.append(
            f"mean_luma ({avg_luma:.1f}) outside target [{thresholds['mean_luma_min']:.1f}..{thresholds['mean_luma_max']:.1f}]"
        )
    if avg_shadow < thresholds["shadow_ratio_min"] or avg_shadow > thresholds["shadow_ratio_max"]:
        advisories.append(
            f"shadow_pixel_ratio ({avg_shadow:.2%}) outside target "
            f"[{thresholds['shadow_ratio_min']:.0%}..{thresholds['shadow_ratio_max']:.0%}]"
        )

    report: Dict[str, Any] = {
        "scene": str(scene_path),
        "rustren_bin": rustren_bin,
        "validate_ok": validate_ok,
        "validate_warning_count": len(validate_warnings),
        "validate_warnings": validate_warnings,
        "contact_sheet": str(sheet_path) if sheet_ok else None,
        "thresholds": thresholds,
        "summary": {
            "frames_measured": len(valid_frames),
            "mean_luma_0_255": avg_luma,
            "shadow_pixel_ratio": avg_shadow,
            "dynamic_contrast_p95_p05": avg_contrast,
            "style_advisories": advisories,
        },
        "frames": frame_reports,
    }
    if not validate_ok:
        report["validate_error"] = validate_raw

    report_path = out_dir / "qa_report.json"
    report_path.write_text(json.dumps(report, indent=2), encoding="utf-8")
    return report


def main() -> int:
    parser = argparse.ArgumentParser(
        description="Zero-dep dark-story pre-render QA: rustren validate + native contact sheet + luma/shadow stats"
    )
    parser.add_argument("scene_json", help="Path to scene.json")
    parser.add_argument("--out-dir", "-o", default="qa_out", help="Output directory for contact sheet & qa_report.json")
    parser.add_argument("--times", help="Comma-separated timestamps in seconds (default: 6 evenly spaced)")
    parser.add_argument("--cols", type=int, default=3, help="Contact sheet columns (default: 3)")
    parser.add_argument("--rustren-bin", help="Explicit path to rustren binary")
    parser.add_argument("--metrics", help="Optional path to style_metrics.json")
    parser.add_argument("--json", action="store_true", help="Print full JSON report to stdout")
    args = parser.parse_args()

    rustren_bin = resolve_rustren_bin(args.rustren_bin)
    thresholds = load_thresholds(Path(args.metrics) if args.metrics else None)
    times = [float(x) for x in args.times.split(",") if x.strip()] if args.times else None

    report = run_qa(
        Path(args.scene_json),
        Path(args.out_dir),
        rustren_bin,
        times,
        max(1, args.cols),
        thresholds,
    )

    if args.json:
        print(json.dumps(report, indent=2))
    else:
        s = report["summary"]
        print(
            f"dark-story qa_shot: validate={'OK' if report['validate_ok'] else 'FAIL'} "
            f"({report['validate_warning_count']} warning(s)) | "
            f"luma={s['mean_luma_0_255']:.1f}/255 | "
            f"shadow={s['shadow_pixel_ratio']:.1%} | "
            f"contrast={s['dynamic_contrast_p95_p05']:.0f} | "
            f"sheet={report['contact_sheet']}"
        )
        for adv in s["style_advisories"]:
            print(f"  advisory: {adv}")

    ok = report["validate_ok"] and report["summary"]["frames_measured"] > 0 and report["contact_sheet"] is not None
    return 0 if ok else 1


if __name__ == "__main__":
    raise SystemExit(main())
