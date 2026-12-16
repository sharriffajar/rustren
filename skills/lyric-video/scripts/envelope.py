#!/usr/bin/env python3
"""envelope.py — real audio amplitude -> rustren keyframes (stdlib only).

`waveform` layers in schema 1.2 are procedural (sin/cos of `time_sec`), not driven by
the actual mix. This script bakes the *measured* RMS envelope so a scene can react to
real audio without any audio-graph support in the renderer.

Output (default): {"fps", "duration_sec", "source", "frames": [{"t","v"}]} with v in 0..1.
`--keyframes` writes a manual-paste rustren keyframe array instead — that array is *not*
accepted by `build.py --pulse`, which expects the default frames document.

Usage:
  python3 envelope.py track.wav --fps 15 --out env.json
  python3 envelope.py track.wav --fps 15 --keyframes --scale 0.35 --base 0.90 > pulse.json
"""

from __future__ import annotations

import argparse
import array
import json
import math
import sys
import warnings
import wave

try:
    with warnings.catch_warnings():
        warnings.simplefilter("ignore", DeprecationWarning)
        import audioop as _audioop
except ImportError:  # Python 3.13+ removed stdlib audioop
    _audioop = None


def read_mono(path: str) -> tuple[array.array, int]:
    with wave.open(path, "rb") as w:
        ch, width, rate, n = w.getnchannels(), w.getsampwidth(), w.getframerate(), w.getnframes()
        raw = w.readframes(n)
    if ch <= 0:
        sys.exit(f"error: invalid channel count {ch}")
    use_c = _audioop is not None and sys.byteorder == "little"
    if use_c and width in (1, 2, 3, 4):
        if width == 1:
            pcm16 = _audioop.lin2lin(_audioop.bias(raw, 1, -128), 1, 2)
        elif width == 2:
            pcm16 = raw
        else:
            pcm16 = _audioop.lin2lin(raw, width, 2)
        if ch == 2:
            pcm16 = _audioop.tomono(pcm16, 2, 0.5, 0.5)
            return array.array("h", pcm16), rate
        data = array.array("h", pcm16)
    elif width == 1:
        data = array.array("B", raw)
        data = array.array("h", ((b - 128) << 8 for b in data))
    elif width == 2:
        data = array.array("h", raw)
        if sys.byteorder == "big":
            data.byteswap()
    elif width == 3:
        data = array.array(
            "h",
            (int.from_bytes(raw[i + 1 : i + 3], "little", signed=True)
             for i in range(0, len(raw) - 2, 3)),
        )
    elif width == 4:
        tmp = array.array("i", raw)
        if sys.byteorder == "big":
            tmp.byteswap()
        data = array.array("h", (v >> 16 for v in tmp))
    else:
        sys.exit(f"error: unsupported sample width {width} bytes")
    if ch == 2 and _audioop is not None:
        data = array.array("h", _audioop.tomono(data.tobytes(), 2, 0.5, 0.5))
    elif ch > 1:
        mono = array.array("h", (0 for _ in range(len(data) // ch)))
        for i in range(len(mono)):
            s = 0
            for c in range(ch):
                s += data[i * ch + c]
            mono[i] = int(s / ch)
        data = mono
    return data, rate


def rms_envelope(samples: array.array, rate: int, fps: float) -> list[float]:
    if rate <= 0 or fps <= 0:
        raise ValueError("rate and fps must be greater than 0")
    total = len(samples)
    if total == 0:
        return []
    hop = max(1, int(round(rate / fps)))
    inv_scale = 1.0 / 32768.0
    if _audioop is not None and isinstance(samples, array.array) and samples.typecode == "h":
        mv = memoryview(samples)
        return [_audioop.rms(mv[start : start + hop], 2) * inv_scale for start in range(0, total, hop)]
    sumprod = getattr(math, "sumprod", None)
    out = []
    for start in range(0, total, hop):
        chunk = samples[start : start + hop]
        n = len(chunk)
        if sumprod is not None:
            acc = sumprod(chunk, chunk)
        else:
            acc = 0
            for v in chunk:
                acc += v * v
        out.append(math.sqrt(acc / n) * inv_scale)
    return out


def smooth(vals: list[float], attack: float = 0.55, release: float = 0.18) -> list[float]:
    out, y = [], 0.0
    for v in vals:
        a = attack if v > y else release
        y += a * (v - y)
        out.append(y)
    # 3-tap moving average to kill single-frame spikes
    sm = []
    for i in range(len(out)):
        lo, hi = max(0, i - 1), min(len(out), i + 2)
        sm.append(sum(out[lo:hi]) / (hi - lo))
    return sm


def normalise(vals: list[float], pct: float = 0.97,
              floor_pct: float = 0.05) -> tuple[list[float], float, float]:
    """Map [p(floor) .. p(pct)] onto 0..1 so quiet sections actually read as quiet."""
    if not vals:
        return [], 0.0, 0.0
    clean = [v if math.isfinite(v) else 0.0 for v in vals]
    fp = min(1.0, max(0.0, floor_pct))
    hp = min(1.0, max(fp, pct))
    s = sorted(clean)
    lo = s[min(len(s) - 1, int(len(s) * fp))]
    hi = s[min(len(s) - 1, int(len(s) * hp))]
    span = max(1e-9, hi - lo)
    return [min(1.0, max(0.0, (v - lo) / span)) for v in clean], hi, lo


def main() -> None:
    ap = argparse.ArgumentParser(description="Bake a measured RMS envelope into rustren keyframes")
    ap.add_argument("wav", help="mono/stereo PCM wav (16-bit recommended)")
    ap.add_argument("--fps", type=float, default=15.0, help="envelope frame rate (default 15)")
    ap.add_argument("--out", help="output JSON (default: stdout)")
    ap.add_argument("--keyframes", action="store_true", help="emit a rustren keyframe array")
    ap.add_argument("--base", type=float, default=1.0, help="keyframe value at silence")
    ap.add_argument("--scale", type=float, default=0.0, help="added value at full amplitude")
    ap.add_argument("--gain", type=float, default=1.0, help="pre-normalise gain")
    args = ap.parse_args()

    if args.fps <= 0:
        sys.exit("error: --fps must be greater than 0")

    samples, rate = read_mono(args.wav)
    if rate <= 0:
        sys.exit("error: wav has no sample rate")
    vals = smooth(rms_envelope(samples, rate, args.fps))
    vals, ref, floor = normalise([min(1.0, v * args.gain) for v in vals])
    dur = len(samples) / rate

    if args.keyframes:
        doc = [{"time": round(i / args.fps, 3),
                "value": round(args.base + args.scale * v, 4),
                "easing": "linear"} for i, v in enumerate(vals)]
    else:
        doc = {"source": args.wav, "fps": args.fps, "duration_sec": round(dur, 3),
               "rms_ref": round(ref, 5), "rms_floor": round(floor, 5),
               "frames": [{"t": round(i / args.fps, 3), "v": round(v, 4)}
                          for i, v in enumerate(vals)]}

    text = json.dumps(doc, ensure_ascii=False)
    if args.out:
        with open(args.out, "w", encoding="utf-8") as fh:
            fh.write(text)
        print(f"frames={len(vals)} fps={args.fps} duration={dur:.2f}s -> {args.out}")
    else:
        print(text)


if __name__ == "__main__":
    main()
