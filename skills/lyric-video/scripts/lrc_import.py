#!/usr/bin/env python3
"""lrc_import.py — .lrc -> words.json (the caption-clips contract).

Supports:
  * plain LRC:        [00:12.34] a full line of lyrics
  * enhanced LRC:     [00:12.34] <00:12.34>Ka <00:12.61>ta <00:13.02>ku
  * multiple stamps:  [00:12.34][00:52.10] chorus line
  * metadata:         [ti:], [ar:], [al:], [by:], [offset:+/-ms]

Plain LRC only carries line timings. Words are then spread across the line window
and every affected line is flagged `estimated_timing`. Without --spread a plain file
is rejected instead of pretending to be word-synced.

Output matches skills/caption-clips/scripts/ingest.py:
  {"meta": {...}, "lines": [{"i","t0","t1","text","words":[idx]}],
   "words": [{"t0","t1","text","line","conf"}], "flags": [...]}
"""

from __future__ import annotations

import argparse
import json
import os
import re
import subprocess
import sys

STAMP = re.compile(r"\[(\d{1,3}):(\d{2})(?:[.:](\d{1,3}))?\]")
WORD_TAG = re.compile(r"<(\d{1,3}):(\d{2})(?:[.:](\d{1,3}))?>")
META = re.compile(r"^\[(ti|ar|al|by|offset|length|re|ve):(.*)\]$", re.I)
MAX_LINE_CHARS = 42
CPS = 13.0          # characters per second used when spreading plain LRC


def to_sec(m: str, s: str, frac: str | None) -> float:
    f = int(frac) / (10 ** len(frac)) if frac else 0.0
    return int(m) * 60 + int(s) + f


def _enhanced_words(body: str) -> list[tuple[float | None, str]]:
    """Split an enhanced-LRC body into (start_or_None, word) tokens."""
    marks = list(WORD_TAG.finditer(body))
    if not marks:
        return [(None, w) for w in body.split()]

    tokens: list[tuple[float | None, str]] = []
    head = body[:marks[0].start()].split()
    tokens.extend((None, w) for w in head)
    for i, m in enumerate(marks):
        start = to_sec(*m.groups())
        seg_end = marks[i + 1].start() if i + 1 < len(marks) else len(body)
        seg = body[m.end():seg_end]
        for piece in seg.split():
            tokens.append((start, piece))
            start = None          # only the first token of the tag is timed
    return tokens


def parse(path: str) -> tuple[list[dict], dict]:
    with open(path, encoding="utf-8-sig", errors="replace") as fh:
        raw = fh.read()
    offset_ms = 0.0
    meta: dict = {}
    events: list[dict] = []

    for raw_line in raw.replace("\r", "").split("\n"):
        line = raw_line.strip()
        if not line:
            continue
        m = META.match(line)
        if m:
            key, val = m.group(1).lower(), m.group(2).strip()
            meta[key] = val
            if key == "offset":
                try:
                    offset_ms = float(val)
                except ValueError:
                    pass
            continue
        stamps = [to_sec(a, b, c) for a, b, c in STAMP.findall(line)]
        if not stamps:
            continue
        body = STAMP.sub("", line).strip()
        tokens = _enhanced_words(body)
        text = re.sub(r"\s+", " ", " ".join(w for _t, w in tokens)).strip()
        shift = offset_ms / 1000.0
        base = stamps[0]
        for t in stamps:
            # a repeated stamp repeats the whole line later: rebase its word tags
            delta = t - base
            events.append({
                "t0": round(max(0.0, t + shift), 3),
                "text": text,
                "tokens": [(None if tt is None else max(0.0, tt + shift + delta), w)
                           for tt, w in tokens],
            })
    events.sort(key=lambda e: e["t0"])
    return events, meta


def _interpolate_starts(starts: list[float | None], line_start: float,
                        line_end: float, count: int) -> list[float]:
    """Fill missing word stamps between the nearest known ones (never all at one time)."""
    known = [(i, t) for i, t in enumerate(starts) if t is not None]
    out: list[float] = []
    for i in range(count):
        if starts[i] is not None:
            out.append(float(starts[i]))
            continue
        prev = max([(j, t) for j, t in known if j < i], default=None)
        nxt = min([(j, t) for j, t in known if j > i], default=None)
        p_i, p_t = prev if prev is not None else (-1, line_start)
        n_i, n_t = nxt if nxt is not None else (count, line_end)
        span = max(1, n_i - p_i)
        step = (n_t - p_t) / span
        if step <= 0:
            step = max(0.08, 1.0 / CPS)
        out.append(p_t + step * (i - p_i))
    return out


def build_words(events: list[dict], duration: float, spread: bool) -> tuple[list, list, list]:
    lines, words, flags = [], [], []
    for idx, ev in enumerate(events):
        if not ev["text"]:
            continue
        nxt = next((e["t0"] for e in events[idx + 1:] if e["t0"] > ev["t0"]), None)
        end = nxt if nxt is not None else min(duration or ev["t0"] + 4.0, ev["t0"] + 4.0)
        toks = [w for _t, w in ev["tokens"]]
        starts = [t for t, _w in ev["tokens"]]
        line_words: list[dict] = []

        if any(s is not None for s in starts):
            missing = sum(1 for s in starts if s is None)
            filled = _interpolate_starts(starts, ev["t0"], end, len(toks))
            # keep words inside their line and strictly increasing, even when a
            # negative [offset:] clamped the line start to 0
            if filled[0] < ev["t0"]:
                pad = ev["t0"] - filled[0]
                filled = [t + pad for t in filled]
            for j in range(1, len(filled)):
                filled[j] = max(filled[j], filled[j - 1] + 0.01)
            if missing:
                flags.append({"line": len(lines), "kind": "partial_tags",
                              "detail": f"{missing}/{len(toks)} words had no <tag>; interpolated"})
            for j, wtxt in enumerate(toks):
                st = filled[j]
                if j + 1 < len(filled):
                    nx = filled[j + 1]
                else:
                    hold = max(0.35, len(wtxt) / CPS + 0.35)
                    nx = min(max(end, st + 0.12), st + hold)
                line_words.append({"t0": round(st, 3), "t1": round(max(nx, st + 0.08), 3),
                                   "text": wtxt, "conf": 1.0})
        else:
            if not spread:
                flags.append({"line": len(lines), "kind": "needs_spread",
                              "detail": "plain LRC has no per-word timing (re-run with --spread)"})
                continue
            est = max(0.05, min(max(0.0, end - ev["t0"]),
                                max(0.25, len(ev["text"]) / CPS)))
            step = est / max(1, len(toks))
            for j, wtxt in enumerate(toks):
                st = ev["t0"] + j * step
                line_words.append({"t0": round(st, 3), "t1": round(st + step, 3),
                                   "text": wtxt, "conf": 0.5})
            flags.append({"line": len(lines), "kind": "estimated_timing",
                          "detail": f"{len(toks)} words spread over {est:.2f}s"})

        if not line_words:
            continue
        w_start = len(words)
        li = len(lines)
        for lw in line_words:
            words.append({**lw, "line": li})
        text = " ".join(w["text"] for w in line_words)
        lines.append({"i": li, "t0": line_words[0]["t0"], "t1": line_words[-1]["t1"],
                      "text": text, "words": list(range(w_start, len(words)))})
        if len(text) > MAX_LINE_CHARS:
            flags.append({"line": li, "kind": "long_line", "detail": f"{len(text)} chars"})
    return lines, words, flags


def audio_duration(path: str | None) -> float:
    if not path or not os.path.exists(path):
        return 0.0
    from shutil import which
    ff = which("ffprobe")
    if not ff:
        return 0.0
    out = subprocess.run([ff, "-v", "error", "-show_entries", "format=duration",
                          "-of", "csv=p=0", path], capture_output=True, text=True)
    try:
        return float(out.stdout.strip())
    except ValueError:
        return 0.0


def main() -> None:
    ap = argparse.ArgumentParser(description="Convert .lrc lyrics into words.json for caption-clips build.py")
    ap.add_argument("lrc", help="input .lrc file")
    ap.add_argument("--out", default="words.json")
    ap.add_argument("--audio", help="track, used only to bound the last line / fill duration")
    ap.add_argument("--duration", type=float, help="override track duration in seconds")
    ap.add_argument("--spread", action="store_true",
                    help="allow plain (line-only) LRC by spreading words; flags every line")
    ap.add_argument("--lang", default="und")
    args = ap.parse_args()

    events, meta = parse(args.lrc)
    if not events:
        sys.exit("error: no timed lines found (expected [mm:ss.xx] prefixes)")
    duration = args.duration or audio_duration(args.audio)
    lines, words, flags = build_words(events, duration, args.spread)
    if not lines:
        sys.exit("error: plain LRC detected — re-run with --spread, or supply an enhanced .lrc")

    doc = {
        "meta": {"source": os.path.abspath(args.lrc), "lang": args.lang,
                 "origin": "lrc", "duration_sec": round(duration, 2),
                 "title": meta.get("ti"), "artist": meta.get("ar")},
        "lines": lines, "words": words, "flags": flags,
    }
    with open(args.out, "w", encoding="utf-8") as fh:
        json.dump(doc, fh, ensure_ascii=False, indent=1)
    est = sum(1 for f in flags if f["kind"] in ("estimated_timing", "needs_spread"))
    title = f" ({meta.get('ti')} / {meta.get('ar')})" if meta else ""
    print(f"lines={len(lines)} words={len(words)} estimated_lines={est} -> {args.out}{title}")


if __name__ == "__main__":
    main()
