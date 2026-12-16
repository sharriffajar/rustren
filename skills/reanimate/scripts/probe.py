#!/usr/bin/env python3
"""Bounded dissection of a local reference video, GIF, or still.

Writes into --out: probe.json, frames/index.json, sheet.png, sheet.json.
No ML, no OCR, no browser. Requires ffmpeg and ffprobe. `rustren beats` is
optional; when it is absent the beats field is null with a reason.

This script measures. It does not decide. The agent writes style.md.
"""

from __future__ import annotations

import argparse
import bisect
import hashlib
import json
import re
import shutil
import struct
import subprocess
import sys
from collections import Counter
from pathlib import Path

_QUANT_LUT = bytes((b >> 3) << 3 for b in range(256))
_RGB3_STRUCT = struct.Struct("3s")

MAX_FRAMES = 24
LONG_EDGE = 720
SHEET_COLS = 4
MAX_TILES_PER_SHEET = 12
SCDET_THRESHOLD = 10.0  # scdet scores are percent (0-100); 10 is the ffmpeg default
MIN_CUT_GAP = 0.40
MAX_PALETTE = 6
ROLE_MIN_SHARE = 0.006   # text/ink covers little area; 0.6% still classifies
ROLE_MIN_CHROMA = 32     # warm whites sit near 24 and are ink, not accent
ROLE_MIN_CONTRAST = 40   # luma distance from bg before a colour is called ink
BEATS_EXCERPT = 60.0

VIDEO_EXT = {".mp4", ".mov", ".webm", ".mkv", ".m4v", ".avi"}
STILL_EXT = {".png", ".jpg", ".jpeg", ".webp"}
GIF_EXT = {".gif"}

_SCORE_RE = re.compile(r"lavfi\.scd\.score=([0-9.]+)")
_PTS_RE = re.compile(r"pts_time:([0-9.]+)")


class InputError(Exception):
    """Bad or unsupported input: exit code 2."""


# ---------------------------------------------------------------- pure helpers


def parse_scdet(text: str) -> list[tuple[float, float]]:
    """Parse `metadata=mode=print` output into [(t_sec, score), ...]."""
    series: list[tuple[float, float]] = []
    pending: float | None = None
    for line in text.splitlines():
        m = _PTS_RE.search(line)
        if m and line.lstrip().startswith("frame:"):
            pending = float(m.group(1))
            continue
        s = _SCORE_RE.search(line)
        if s and pending is not None:
            series.append((pending, float(s.group(1))))
            pending = None
    return series


def cuts_from_series(
    series: list[tuple[float, float]],
    threshold: float = SCDET_THRESHOLD,
    min_gap: float = MIN_CUT_GAP,
    floor: float = 1.0,
    window: float = 0.5,
    factor: float = 2.5,
) -> list[float]:
    """Strong scores are cuts; weak ones need local prominence.

    scdet scores luma only, so a hard cut between two shots of equal
    brightness (e.g. red to blue) scores just above zero. Requiring the
    weak candidate to stand out from nearby frames recovers those without
    turning ordinary motion into cuts.
    """
    if not series:
        return []
    is_sorted = all(series[i][0] <= series[i + 1][0] for i in range(len(series) - 1))
    ordered = series if is_sorted else sorted(series, key=lambda item: item[0])
    times = [tt for tt, _ in ordered]
    scores = [s for _, s in ordered]

    cuts: list[float] = []
    last = -1e9
    for t, score in series:
        if t <= 0.0 or score < floor:
            continue
        if t - last < min_gap:
            continue
        if score < threshold:
            lo = bisect.bisect_left(times, t - window - 1e-9)
            hi = bisect.bisect_right(times, t + window + 1e-9)
            local = sorted(
                scores[k]
                for k in range(lo, hi)
                if 0.10 < abs(times[k] - t) <= window
            )
            bg = local[len(local) // 2] if local else 0.0
            if score < max(floor, bg * factor):
                continue
        cuts.append(round(t, 3))
        last = t
    return cuts


def shot_windows(cuts: list[float], duration: float) -> list[tuple[float, float]]:
    dur = max(duration, 0.0)
    clean_cuts = sorted({c for c in cuts if 0.0 < c < dur})
    edges = [0.0] + clean_cuts + [dur]
    out: list[tuple[float, float]] = []
    for start, end in zip(edges, edges[1:]):
        if end - start > 1e-6:
            out.append((round(start, 3), round(end, 3)))
    return out or [(0.0, round(dur, 3))]


def derive_interval(cuts: list[float], duration: float) -> float:
    """Sample interval from the edit cadence: half a typical shot, clamped."""
    if duration <= 0.0:
        return 0.5
    if cuts:
        gaps = sorted(b - a for a, b in shot_windows(cuts, duration))
        base = gaps[len(gaps) // 2]
    else:
        base = duration / 6.0
    return round(min(max(base / 2.0, 0.5), 2.0), 2)


def pick_sample_times(
    cuts: list[float],
    duration: float,
    interval: float,
    cap: int = MAX_FRAMES,
) -> list[float]:
    """Cut starts first, then shot midpoints, then interval samples."""
    if duration <= 0.0:
        return [0.0]
    if interval <= 0.0:
        interval = 0.5
    windows = shot_windows(cuts, duration)
    priority: list[float] = [0.0]
    priority += list(cuts)
    priority += [round((a + b) / 2.0, 3) for a, b in windows]
    t = interval
    while t < duration:
        priority.append(round(t, 3))
        t += interval
    picked: list[float] = []
    for t in priority:
        if t >= duration:
            continue
        if any(abs(t - p) < 0.02 for p in picked):
            continue
        picked.append(t)
        if len(picked) >= cap:
            break
    return sorted(picked)


def motion_for_window(
    series: list[tuple[float, float]], start: float, end: float
) -> dict:
    scores = [s for t, s in series if start < t < end]
    if not scores:
        return {"mean_change": 0.0, "peak_change": 0.0, "samples": 0}
    return {
        "mean_change": round(sum(scores) / len(scores), 4),
        "peak_change": round(max(scores), 4),
        "samples": len(scores),
    }


def palette_from_rgb(buf: bytes, top: int = MAX_PALETTE) -> list[dict]:
    """Quantise raw RGB24 to top-N colours with roles and shares."""
    total = len(buf) // 3
    if total <= 0 or top <= 0:
        return []
    quantised = bytes(buf[: total * 3]).translate(_QUANT_LUT)
    counts = Counter(_RGB3_STRUCT.iter_unpack(quantised))
    ranked = [
        ((raw_rgb[0], raw_rgb[1], raw_rgb[2]), count)
        for (raw_rgb,), count in counts.most_common(top)
    ]
    cols = [
        {
            "hex": "#%02X%02X%02X" % key,
            "share": round(count / total, 3),
            "chroma": max(key) - min(key),
            "luma": (key[0] * 299 + key[1] * 587 + key[2] * 114) // 1000,
        }
        for key, count in ranked
    ]
    roles: list[str] = []
    bg_luma = cols[0]["luma"]
    candidates = [c for c in cols[1:] if c["share"] >= ROLE_MIN_SHARE]
    accent = None
    if candidates:
        chroma_pick = max(candidates, key=lambda c: (c["chroma"], c["share"]))
        if chroma_pick["chroma"] >= ROLE_MIN_CHROMA:
            accent = chroma_pick
    ink = None
    rest = [c for c in candidates if c is not accent]
    if rest:
        ink = max(rest, key=lambda c: (abs(c["luma"] - bg_luma), c["share"]))
    for idx, c in enumerate(cols):
        if idx == 0:
            role = "bg"
        elif c is accent:
            role = "accent"
        elif c is ink and abs(c["luma"] - bg_luma) >= ROLE_MIN_CONTRAST:
            role = "ink"
        else:
            role = "neutral"
        roles.append(role)
        c["role"] = role
    for c in cols:
        for k in ("chroma", "luma"):
            c.pop(k, None)
    return cols


def bpm_from_times(times: list[float]) -> float | None:
    if len(times) < 2:
        return None
    gaps = sorted(b - a for a, b in zip(times, times[1:]) if b > a)
    if not gaps:
        return None
    med = gaps[len(gaps) // 2]
    if med <= 0:
        return None
    return round(60.0 / med, 1)


def sampled_shots(
    windows: list[tuple[float, float]], times: list[float]
) -> list[tuple[float, float]]:
    """Shots that actually contain a sampled frame; bounds probe.json size."""
    picked = [
        (a, b)
        for a, b in windows
        if (a == b == 0.0) or any(a <= t < b for t in times)
    ]
    return picked or windows[:1]


# ------------------------------------------------------------- subprocess glue


def run(cmd: list[str], cwd: Path) -> subprocess.CompletedProcess:
    return subprocess.run(
        cmd, cwd=str(cwd), capture_output=True, text=True, errors="replace"
    )


def die(msg: str, code: int = 2) -> None:
    print(f"error: {msg}", file=sys.stderr)
    raise SystemExit(code)


def warn(msg: str) -> None:
    print(f"warning: {msg}", file=sys.stderr)


def preflight() -> None:
    for tool in ("ffmpeg", "ffprobe"):
        if not shutil.which(tool):
            die(f"{tool} not found on PATH")
    out = subprocess.run(
        ["ffmpeg", "-hide_banner", "-filters"],
        capture_output=True,
        text=True,
        errors="replace",
    ).stdout
    for flt in ("scdet", "tile", "scale"):
        if f" {flt} " not in out:
            die(f"ffmpeg build is missing the '{flt}' filter")


def probe_media(path: Path) -> dict:
    res = subprocess.run(
        [
            "ffprobe", "-v", "error", "-print_format", "json",
            "-show_format", "-show_streams", str(path),
        ],
        capture_output=True,
        text=True,
        errors="replace",
    )
    if res.returncode != 0:
        raise InputError(res.stderr.strip() or "ffprobe failed")
    data = json.loads(res.stdout or "{}")
    vstream = next(
        (s for s in data.get("streams", []) if s.get("codec_type") == "video"), None
    )
    if vstream is None:
        raise InputError("no video stream")
    astream = next(
        (s for s in data.get("streams", []) if s.get("codec_type") == "audio"), None
    )

    def ratio(s: str | None) -> float:
        if not s or s in ("0/0", "N/A"):
            return 0.0
        if "/" in s:
            a, b = s.split("/", 1)
            try:
                return float(a) / float(b) if float(b) else 0.0
            except ValueError:
                return 0.0
        try:
            return float(s)
        except ValueError:
            return 0.0

    fps = ratio(vstream.get("avg_frame_rate")) or ratio(vstream.get("r_frame_rate"))
    duration = ratio(data.get("format", {}).get("duration")) or ratio(
        vstream.get("duration")
    )
    return {
        "width": int(vstream.get("width") or 0),
        "height": int(vstream.get("height") or 0),
        "fps": round(fps, 3),
        "duration_sec": round(duration, 3),
        "has_audio": astream is not None,
    }


def sha256_12(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as fh:
        for chunk in iter(lambda: fh.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()[:12]


def scdet_series(path: Path, work: Path) -> list[tuple[float, float]]:
    res = run(
        [
            "ffmpeg", "-hide_banner", "-nostats", "-i", str(path),
            "-vf", f"scdet=threshold={SCDET_THRESHOLD},metadata=mode=print:file=_scdet.txt",
            "-f", "null", "-",
        ],
        work,
    )
    meta = work / "_scdet.txt"
    if res.returncode != 0 or not meta.exists():
        raise InputError(res.stderr.strip()[-400:] or "scene detection failed")
    series = parse_scdet(meta.read_text(errors="replace"))
    meta.unlink(missing_ok=True)
    return series


def copy_font(work: Path) -> str | None:
    root = Path(__file__).resolve().parents[3]
    src = root / "skills" / "caption-clips" / "assets" / "fonts" / "Inter-Black.ttf"
    if not src.exists():
        return None
    shutil.copyfile(src, work / "_font.ttf")
    return "_font.ttf"


def extract_frames(
    path: Path,
    work: Path,
    times: list[float],
    font: str | None,
) -> list[Path]:
    """One seek per timestamp: correct on CFR, VFR, and GIF timelines."""
    (work / "frames").mkdir(exist_ok=True)
    out: list[Path] = []
    for i, t in enumerate(times, start=1):
        dst = work / "frames" / f"f_{i:03d}.png"
        chain = f"scale='min({LONG_EDGE},iw)':-2"
        if font:
            label = f"t={t:.2f}s {i}/{len(times)}"
            chain += (
                f",drawtext=fontfile={font}:text='{label}'"
                ":x=6:y=6:fontsize=18:fontcolor=white:box=1:boxcolor=black@0.55"
            )
        res = run(
            [
                "ffmpeg", "-hide_banner", "-nostats", "-ss", f"{t:.3f}",
                "-i", str(path), "-vf", chain, "-frames:v", "1", str(dst), "-y",
            ],
            work,
        )
        if res.returncode != 0 or not dst.exists():
            raise InputError(res.stderr.strip()[-400:] or "frame extraction failed")
        out.append(dst)
    return out


def still_frame(path: Path, work: Path) -> list[Path]:
    (work / "frames").mkdir(exist_ok=True)
    res = run(
        [
            "ffmpeg", "-hide_banner", "-nostats", "-i", str(path),
            "-vf", f"scale='min({LONG_EDGE},iw)':-2", "-frames:v", "1",
            "frames/f_001.png", "-y",
        ],
        work,
    )
    if res.returncode != 0:
        raise InputError(res.stderr.strip()[-400:] or "could not read image")
    return [work / "frames" / "f_001.png"]


def build_sheets(frames: list[Path], work: Path) -> list[str]:
    """Tile frames into sheets of at most 12, four columns."""
    made: list[str] = []
    for start in range(0, len(frames), MAX_TILES_PER_SHEET):
        chunk = frames[start : start + MAX_TILES_PER_SHEET]
        cols = min(SHEET_COLS, len(chunk))
        rows = (len(chunk) + cols - 1) // cols
        name = "sheet.png" if start == 0 else f"sheet_{start // MAX_TILES_PER_SHEET + 1}.png"
        res = run(
            [
                "ffmpeg", "-hide_banner", "-nostats", "-framerate", "1",
                "-start_number", str(start + 1), "-i", "frames/f_%03d.png",
                "-vf", f"tile={cols}x{rows}:padding=6:margin=6",
                "-frames:v", "1", name, "-y",
            ],
            work,
        )
        if res.returncode != 0:
            raise InputError(res.stderr.strip()[-400:] or "sheet failed")
        made.append(name)
    return made


def palette_at(path: Path, t: float, work: Path) -> list[dict]:
    res = subprocess.run(
        [
            "ffmpeg", "-hide_banner", "-nostats", "-ss", f"{t:.3f}", "-i", str(path),
            "-frames:v", "1", "-vf", "scale=96:-2",
            "-f", "rawvideo", "-pix_fmt", "rgb24", "-",
        ],
        cwd=str(work),
        capture_output=True,
    )
    if res.returncode != 0:
        return []
    return palette_from_rgb(res.stdout)


def beats(path: Path, work: Path, duration: float, has_audio: bool) -> dict:
    null = {"source": None, "bpm": None, "first": [], "null_reason": None}
    if not has_audio:
        null["null_reason"] = "input has no audio"
        return null
    rustren = shutil.which("rustren")
    if not rustren:
        null["null_reason"] = "rustren not on PATH"
        return null
    limit = min(max(duration, 1.0), BEATS_EXCERPT)
    wav = work / "_beats.wav"
    res = run(
        [
            "ffmpeg", "-hide_banner", "-nostats", "-i", str(path), "-t", f"{limit:.3f}",
            "-vn", "-ac", "1", "-ar", "22050", "-c:a", "pcm_s16le", str(wav), "-y",
        ],
        work,
    )
    if res.returncode != 0 or not wav.exists():
        null["null_reason"] = "audio excerpt failed"
        return null
    res = run([rustren, "beats", str(wav)], work)
    wav.unlink(missing_ok=True)
    if res.returncode != 0:
        null["null_reason"] = "rustren beats failed"
        return null
    try:
        times = json.loads(res.stdout or "[]")
    except json.JSONDecodeError:
        null["null_reason"] = "rustren beats returned non-JSON"
        return null
    times = [round(float(t), 3) for t in times if float(t) <= limit]
    return {
        "source": "rustren beats",
        "bpm": bpm_from_times(times),
        "first": times[:8],
        "null_reason": None if times else "no onsets detected in excerpt",
    }


# ------------------------------------------------------------------ entrypoint


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser(
        prog="probe.py",
        description="Measure a local reference into probe.json + frames + sheet.",
    )
    ap.add_argument("reference", help="local video, GIF, or image")
    ap.add_argument("--out", required=True, help="work directory for this run")
    ap.add_argument("--interval", type=float, default=0.0,
                    help="sample interval in seconds (0 = derived from cuts)")
    ap.add_argument("--max-frames", type=int, default=MAX_FRAMES,
                    help=f"hard frame cap (max {MAX_FRAMES})")
    ap.add_argument("--canvas", default=None, help="target canvas, e.g. 1080x1920")
    ap.add_argument("--no-audio", action="store_true", help="skip beat detection")
    ap.add_argument("--force", action="store_true",
                    help="overwrite a work dir built from a different input")
    args = ap.parse_args(argv)

    ref = Path(args.reference).resolve()
    if not ref.exists():
        die(f"{ref} not found")
    if ref.suffix.lower() not in VIDEO_EXT | STILL_EXT | GIF_EXT:
        die(f"unsupported input: {ref.suffix} (use mp4/mov/webm/mkv/gif/png/jpg/webp)")

    preflight()
    work = Path(args.out).resolve()
    work.mkdir(parents=True, exist_ok=True)
    digest = sha256_12(ref)
    existing = work / "probe.json"
    if existing.exists() and not args.force:
        try:
            old = json.loads(existing.read_text())
        except json.JSONDecodeError:
            old = {}
        if old.get("input", {}).get("sha256_12") not in (None, digest):
            die(f"{work} holds a different input; pass --force to overwrite")
    for stale in ("frames",):
        if (work / stale).exists():
            shutil.rmtree(work / stale)

    try:
        meta = probe_media(ref)
    except InputError as exc:
        die(str(exc))

    kind = "still" if ref.suffix.lower() in STILL_EXT else (
        "gif" if ref.suffix.lower() in GIF_EXT else "video"
    )

    cap = max(1, min(args.max_frames, MAX_FRAMES))
    if args.max_frames > MAX_FRAMES:
        warn(f"--max-frames capped at {MAX_FRAMES} (vision budget)")

    if kind == "still":
        frames = still_frame(ref, work)
        series: list[tuple[float, float]] = []
        cuts: list[float] = []
        times = [0.0]
        windows = [(0.0, 0.0)]
        interval = 0.0
    else:
        series = scdet_series(ref, work)
        cuts = cuts_from_series(series)
        duration = meta["duration_sec"] or (series[-1][0] if series else 0.0)
        meta["duration_sec"] = round(duration, 3)
        interval = args.interval if args.interval > 0 else derive_interval(cuts, duration)
        times = pick_sample_times(cuts, duration, interval, cap)
        windows = shot_windows(cuts, duration)
        font = copy_font(work)
        frames = extract_frames(ref, work, times, font)
        (work / "_font.ttf").unlink(missing_ok=True)

    sampled = sampled_shots(windows, times)
    midpoints = {round((a + b) / 2.0, 3) for a, b in windows}

    shots = []
    for idx, (start, end) in enumerate(sampled):
        mid = 0.0 if kind == "still" else (start + end) / 2.0
        palette = palette_at(ref, mid, work)
        shots.append(
            {
                "index": idx,
                "start": start,
                "end": end,
                "palette_roles": palette,
                "motion": motion_for_window(series, start, end) if series else {
                    "mean_change": 0.0, "peak_change": 0.0, "samples": 0
                },
            }
        )

    sheets = build_sheets(frames, work)
    index = []
    for i, p in enumerate(frames):
        t = times[i] if i < len(times) else None
        if i == 0:
            role = "start"
        elif t is not None and any(abs(t - c) < 0.02 for c in cuts):
            role = "cut"
        elif t is not None and any(abs(t - m) < 0.02 for m in midpoints):
            role = "midpoint"
        else:
            role = "interval"
        shot = next(
            (s["index"] for s in shots if s["start"] <= (t or 0.0) < s["end"]), 0
        )
        index.append({"file": p.name, "t_sec": t, "shot": shot, "role": role})
    (work / "frames" / "index.json").write_text(json.dumps(index, indent=2) + "\n")

    # Keep the sheets and three hero frames; drop the rest.
    heroes: list[dict] = []
    if frames:
        picks = sorted({0, len(frames) // 2, len(frames) - 1})
        for n, i in enumerate(picks, start=1):
            dst = work / f"hero_{n}.png"
            shutil.copyfile(frames[i], dst)
            heroes.append({"file": dst.name, "t_sec": index[i]["t_sec"]})
        for p in frames:
            p.unlink(missing_ok=True)

    probe = {
        "probe_version": 1,
        "input": {
            "path": str(ref),
            "sha256_12": digest,
            "kind": kind,
            "width": meta["width"],
            "height": meta["height"],
            "fps": meta["fps"],
            "duration_sec": meta["duration_sec"],
            "has_audio": meta["has_audio"] and not args.no_audio,
        },
        "tooling": {
            "ffmpeg": ffmpeg_version(),
            "rustren": rustren_version(),
            "generated_at": __import__("datetime").datetime.now().isoformat(timespec="seconds"),
            "params": {
                "scdet": SCDET_THRESHOLD,
                "interval_sec": round(interval, 3),
                "max_frames": cap,
                "long_edge": LONG_EDGE,
            },
        },
        "cuts": cuts,
        "shot_count": len(windows),
        "shots": shots,
        "beats": beats(ref, work, meta["duration_sec"], meta["has_audio"] and not args.no_audio),
        "sheets": sheets,
        "heroes": heroes,
    }
    text = json.dumps(probe, indent=2) + "\n"
    if len(text.encode("utf-8")) > 20000:
        warn("probe.json over 20 KB; writing compact form")
        text = json.dumps(probe, separators=(",", ":")) + "\n"
    (work / "probe.json").write_text(text)

    if args.canvas:
        print(f"canvas: {args.canvas} (composition habits re-derive for this aspect)")
    size_mb = sum(p.stat().st_size for p in work.rglob("*") if p.is_file()) / 1e6
    if size_mb > 200:
        warn(f"{work} is {size_mb:.0f} MB; prune old runs")
    print(
        f"probe: {probe['input']['duration_sec']}s {probe['input']['kind']} "
        f"/ {len(cuts)} cuts / {len(index)} frames / {len(sheets)} sheet(s) "
        f"/ heroes {','.join(h['file'] for h in heroes)} -> {work / 'probe.json'}"
    )
    return 0


def ffmpeg_version() -> str:
    out = subprocess.run(
        ["ffmpeg", "-hide_banner", "-version"],
        capture_output=True, text=True, errors="replace",
    ).stdout.splitlines()
    if not out:
        return "unknown"
    m = re.search(r"version\s+(\S+)", out[0])
    return m.group(1) if m else out[0]


def rustren_version() -> str | None:
    exe = shutil.which("rustren")
    if not exe:
        return None
    res = subprocess.run([exe, "--version"], capture_output=True, text=True, errors="replace")
    return (res.stdout or res.stderr).strip().splitlines()[0] if res.returncode == 0 else None


if __name__ == "__main__":
    try:
        raise SystemExit(main())
    except InputError as exc:
        print(f"error: {exc}", file=sys.stderr)
        raise SystemExit(2)
    except SystemExit:
        raise
    except Exception as exc:  # noqa: BLE001 - top-level guard
        print(f"error: unexpected failure: {exc}", file=sys.stderr)
        raise SystemExit(1)
