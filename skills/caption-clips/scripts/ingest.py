#!/usr/bin/env python3
"""ingest.py — turn a YouTube URL (or local media file) into caption-clips inputs.

Outputs into --out dir:
  source.wav      mono 48 kHz PCM (loudnorm + whisper source)
  source.mp4      720p video, only when the URL is remote (or --video-file given)
  words.json      per-word timing + line grouping + QA flags (schemas below)
  manifest.json   where everything came from and what was skipped

words.json shape (stable, consumed by build.py):
  {
    "meta":   {"source", "lang", "origin": "auto|manual|local|whisper", "duration_sec"},
    "lines":  [{"i", "t0", "t1", "text", "words": [word_index...]}],
    "words":  [{"t0", "t1", "text", "line", "conf": 1.0}],
    "flags":  [{"line", "kind", "detail"}]
  }

Flag kinds: long_line | dense_line | noise_tag | low_conf | gap | empty_line
Only stdlib is used; yt-dlp and ffmpeg are invoked as subprocesses.
"""

from __future__ import annotations

import argparse
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
from dataclasses import dataclass, field

MAX_LINE_CHARS = 42
MAX_LINE_WORDS = 9
NOISE_TAG = re.compile(r"[\[(](musik|music|applause|tepuk tangan|tertawa|laughter|"
                       r"suara|sound|noise|inaudible|tidak jelas)[\])]", re.I)


def log(msg: str) -> None:
    print(msg, flush=True)


def run(cmd: list[str], *, quiet: bool = False) -> subprocess.CompletedProcess:
    if not quiet:
        log("$ " + " ".join(cmd))
    return subprocess.run(cmd, capture_output=True, text=True)


def need(binary: str) -> str:
    path = shutil.which(binary)
    if not path:
        sys.exit(f"error: '{binary}' not found on PATH (pkg install {binary})")
    return path


# --------------------------------------------------------------------------- #
# 1. remote acquisition
# --------------------------------------------------------------------------- #

def probe(url: str) -> dict:
    """Metadata only. Never returns the description or transcript body."""
    ytdlp = need("yt-dlp")
    proc = run([ytdlp, "-J", "--skip-download", "--no-warnings", url], quiet=True)
    if proc.returncode != 0:
        sys.exit(f"error: metadata probe failed\n{proc.stderr.strip()[-800:]}")
    d = json.loads(proc.stdout)
    return {
        "title": d.get("title") or "",
        "channel": d.get("uploader") or "",
        "duration_sec": float(d.get("duration") or 0),
        "live": bool(d.get("is_live")),
        "manual_subs": sorted((d.get("subtitles") or {}).keys()),
        "auto_subs": sorted((d.get("automatic_captions") or {}).keys()),
    }


def pick_lang(meta: dict, prefer: list[str]) -> tuple[str | None, str]:
    """Return (lang, origin). Manual subs win over auto subs, honouring --lang order."""
    for lang in prefer:
        if lang in meta["manual_subs"]:
            return lang, "manual"
    for lang in prefer:
        if lang in meta["auto_subs"]:
            return lang, "auto"
    # fall back to whatever exists, preferring the shortest 2-3 char tag
    for pool, origin in ((meta["manual_subs"], "manual"), (meta["auto_subs"], "auto")):
        local = [l for l in pool if l.startswith("id") or l.startswith("en")]
        if local:
            return local[0], origin
    return None, "none"


def download_subs(url: str, lang: str, origin: str, workdir: str) -> str | None:
    ytdlp = need("yt-dlp")
    flag = "--write-auto-subs" if origin == "auto" else "--write-subs"
    proc = run([
        ytdlp, flag, "--sub-langs", lang, "--sub-format", "json3",
        "--skip-download", "--no-warnings",
        "-o", os.path.join(workdir, "subs.%(ext)s"), url,
    ], quiet=True)
    if proc.returncode != 0:
        log(f"warning: subtitle download failed: {proc.stderr.strip()[-400:]}")
    for ext in ("json3", "vtt", "srt"):
        p = os.path.join(workdir, f"subs.{lang}.{ext}")
        if os.path.exists(p):
            return p
    return None


def download_media(url: str, workdir: str, *, video: bool, max_height: int) -> tuple[str | None, str | None]:
    ytdlp = need("yt-dlp")
    ffmpeg = need("ffmpeg")
    wav = os.path.join(workdir, "source.wav")
    mp4 = os.path.join(workdir, f"source_{max_height}p.mp4") if video else None

    audio_proc = run([
        ytdlp, "-f", "ba/b", "-x", "--audio-format", "wav",
        "--postprocessor-args", "-ac 1 -ar 48000",
        "--no-warnings", "-o", os.path.join(workdir, "audio.%(ext)s"), url,
    ])
    if audio_proc.returncode != 0:
        sys.exit(f"error: audio download failed\n{audio_proc.stderr.strip()[-800:]}")
    src = os.path.join(workdir, "audio.wav")
    if not os.path.exists(src):
        sys.exit("error: yt-dlp produced no audio.wav")
    os.replace(src, wav) if wav != src else None

    if video and mp4:
        vid_proc = run([
            ytdlp, "-f", f"bv*[height<={max_height}]+ba/b[height<={max_height}]",
            "--merge-output-format", "mp4", "--no-warnings",
            "-o", mp4, url,
        ])
        if vid_proc.returncode != 0 or not os.path.exists(mp4):
            log(f"warning: video download failed, continuing audio-only\n{vid_proc.stderr.strip()[-400:]}")
            mp4 = None
    return wav, mp4


def place(src: str, dst: str) -> None:
    """Move across filesystems (Termux $TMPDIR is ext4, /sdcard is FUSE — no hard links)."""
    try:
        os.replace(src, dst)
    except OSError:
        shutil.move(src, dst)


def extract_audio(local: str, workdir: str) -> str:
    ffmpeg = need("ffmpeg")
    wav = os.path.join(workdir, "source.wav")
    proc = run([ffmpeg, "-y", "-i", local, "-vn", "-ac", "1", "-ar", "48000", wav], quiet=True)
    if proc.returncode != 0:
        sys.exit(f"error: ffmpeg audio extraction failed\n{proc.stderr.strip()[-800:]}")
    return wav


# --------------------------------------------------------------------------- #
# 2. timing extraction
# --------------------------------------------------------------------------- #

def parse_json3(path: str) -> list[dict]:
    events = json.load(open(path, encoding="utf-8")).get("events", [])
    lines: list[dict] = []
    for ev in events:
        segs = [s for s in ev.get("segs") or [] if (s.get("utf8") or "").strip()]
        if not segs:
            continue
        t_start = float(ev.get("tStartMs", 0)) / 1000.0
        dur = float(ev.get("dDurationMs", 0)) / 1000.0 or 2.0
        words = []
        for idx, seg in enumerate(segs):
            t0 = t_start + float(seg.get("tOffsetMs", 0)) / 1000.0
            t1 = (t_start + float(segs[idx + 1].get("tOffsetMs", 0)) / 1000.0
                  if idx + 1 < len(segs) else t_start + dur)
            words.append({"t0": round(t0, 3), "t1": round(max(t1, t0 + 0.04), 3),
                          "text": seg["utf8"].strip(), "conf": 1.0})
        if words:
            lines.append({"t0": words[0]["t0"], "t1": words[-1]["t1"], "words": words,
                          "text": " ".join(w["text"] for w in words)})
    return lines


def parse_vtt(path: str) -> list[dict]:
    """Fallback for VTT/SRT: only cue-level timing, so each cue becomes one 'word'."""
    text = open(path, encoding="utf-8", errors="replace").read().replace("\r", "")
    cue = re.compile(r"(?:(\d{2}):)?(\d{2}):(\d{2})[.,](\d{3})\s*-->\s*(?:(\d{2}):)?(\d{2}):(\d{2})[.,](\d{3})")
    lines, current = [], None
    for raw in text.split("\n"):
        m = cue.search(raw)
        if m:
            h1, m1, s1, ms1, h2, m2, s2, ms2 = m.groups()
            current = {"t0": int(h1 or 0) * 3600 + int(m1) * 60 + int(s1) + int(ms1) / 1000,
                       "t1": int(h2 or 0) * 3600 + int(m2) * 60 + int(s2) + int(ms2) / 1000,
                       "buf": []}
            lines.append(current)
        elif current is not None and raw.strip() and not raw.strip().isdigit() \
                and not raw.startswith(("WEBVTT", "Kind:", "Language:")):
            current["buf"].append(re.sub(r"<[^>]+>", "", raw).strip())
    out = []
    for c in lines:
        txt = " ".join(x for x in c["buf"] if x)
        if txt:
            out.append({"t0": round(c["t0"], 3), "t1": round(c["t1"], 3), "text": txt,
                        "words": [{"t0": round(c["t0"], 3), "t1": round(c["t1"], 3),
                                   "text": txt, "conf": 0.6}]})
    return out


# --------------------------------------------------------------------------- #
# 3. QA flags
# --------------------------------------------------------------------------- #

def dedupe(lines: list[dict], window: float = 1.2) -> tuple[list[dict], int]:
    """YouTube rolling auto-captions repeat a line with shifted timing; drop the repeats."""
    out, dropped = [], 0
    for ln in lines:
        key = re.sub(r"\W+", " ", ln["text"].lower()).strip()
        if out:
            prev = out[-1]
            if key and key == re.sub(r"\W+", " ", prev["text"].lower()).strip() \
                    and abs(ln["t0"] - prev["t0"]) <= window:
                dropped += 1
                continue
        out.append(ln)
    return out, dropped


def deoverlap(words: list[dict]) -> int:
    """Clamp per-word windows so consecutive words never overlap (rolling-caption drift)."""
    fixed = 0
    for i, w in enumerate(words):
        if i + 1 < len(words) and w["t1"] > words[i + 1]["t0"]:
            w["t1"] = round(max(words[i + 1]["t0"], w["t0"] + 0.04), 3)
            fixed += 1
        if w["t1"] <= w["t0"]:
            w["t1"] = round(w["t0"] + 0.04, 3)
    return fixed


def normalise(lines: list[dict]) -> tuple[list[dict], list[dict], list[dict]]:
    lines, n_dup = dedupe(lines)
    out_lines, out_words, flags = [], [], []
    if n_dup:
        flags.append({"line": -1, "kind": "dup_lines", "detail": f"{n_dup} repeats dropped"})
    prev_end = 0.0
    for i, ln in enumerate(lines):
        text = re.sub(r"\s+", " ", ln["text"]).strip()
        if not text:
            flags.append({"line": i, "kind": "empty_line", "detail": ""})
            continue
        w_start = len(out_words)
        for w in ln["words"]:
            out_words.append({"t0": w["t0"], "t1": w["t1"], "text": w["text"],
                              "line": len(out_lines), "conf": w.get("conf", 1.0)})
        idx = len(out_lines)
        out_lines.append({"i": idx, "t0": ln["t0"], "t1": ln["t1"], "text": text,
                          "words": list(range(w_start, len(out_words)))})
        if len(text) > MAX_LINE_CHARS:
            flags.append({"line": idx, "kind": "long_line", "detail": f"{len(text)} chars"})
        if len(ln["words"]) > MAX_LINE_WORDS:
            flags.append({"line": idx, "kind": "dense_line", "detail": f"{len(ln['words'])} words"})
        if NOISE_TAG.search(text):
            flags.append({"line": idx, "kind": "noise_tag", "detail": NOISE_TAG.search(text).group(0)})
        if any(w.get("conf", 1.0) < 0.75 for w in ln["words"]):
            flags.append({"line": idx, "kind": "low_conf", "detail": "timing inferred"})
        if ln["t0"] - prev_end > 2.0:
            flags.append({"line": idx, "kind": "gap", "detail": f"{ln['t0'] - prev_end:.1f}s"})
        prev_end = ln["t1"]
    n_fixed = deoverlap(out_words)
    if n_fixed:
        flags.append({"line": -1, "kind": "timing_overlap", "detail": f"{n_fixed} words clamped"})
    return out_lines, out_words, flags


def stats(doc: dict) -> dict:
    words = doc["words"]
    kinds: dict[str, int] = {}
    for f in doc["flags"]:
        kinds[f["kind"]] = kinds.get(f["kind"], 0) + 1
    return {
        "lines": len(doc["lines"]),
        "words": len(words),
        "wpm": round(len(words) / (doc["meta"]["duration_sec"] / 60), 1)
        if doc["meta"]["duration_sec"] else None,
        "coverage_pct": round(100 * sum(w["t1"] - w["t0"] for w in words)
                              / doc["meta"]["duration_sec"], 1) if doc["meta"]["duration_sec"] else None,
        "flag_kinds": kinds,
        "review_lines": len({f["line"] for f in doc["flags"]
                             if f["kind"] != "gap" and f["line"] >= 0}),
    }


# --------------------------------------------------------------------------- #
# main
# --------------------------------------------------------------------------- #

def main() -> None:
    ap = argparse.ArgumentParser(description="Ingest YouTube URL or local media into caption-clips inputs.")
    ap.add_argument("source", help="YouTube URL or path to local audio/video file")
    ap.add_argument("--out", default="ingest_out", help="output directory (default: ingest_out)")
    ap.add_argument("--lang", default="id,en", help="subtitle language priority (default: id,en)")
    ap.add_argument("--max-height", type=int, default=720, help="video height ceiling (default: 720)")
    ap.add_argument("--no-video", action="store_true", help="audio + subtitles only")
    ap.add_argument("--quiet", action="store_true", help="print only the final summary")
    args = ap.parse_args()

    out = os.path.abspath(args.out)
    os.makedirs(out, exist_ok=True)
    prefer = [p.strip() for p in args.lang.split(",") if p.strip()]
    is_url = args.source.startswith(("http://", "https://", "www."))
    manifest: dict = {"source": args.source}

    with tempfile.TemporaryDirectory(prefix="cap_ingest_") as work:
        if is_url:
            meta = probe(args.source)
            if meta["live"]:
                sys.exit("error: live streams are not supported yet")
            lang, origin = pick_lang(meta, prefer)
            manifest.update({"kind": "youtube", "title": meta["title"],
                             "channel": meta["channel"], "duration_sec": meta["duration_sec"],
                             "sub_lang": lang, "sub_origin": origin})
            if not args.quiet:
                log(f"found: {meta['duration_sec']:.0f}s, subs={lang or 'none'} ({origin})")

            sub_path = download_subs(args.source, lang, origin, work) if lang else None
            if not sub_path:
                sys.exit("error: no subtitles available — add whisper support or pass a local file "
                         "with a sidecar .srt/.vtt")
            wav, mp4 = download_media(args.source, work, video=not args.no_video,
                                      max_height=args.max_height)
            parse = parse_json3 if sub_path.endswith(".json3") else parse_vtt
            lines = parse(sub_path)
        else:
            if not os.path.exists(args.source):
                sys.exit(f"error: {args.source} not found")
            manifest.update({"kind": "local", "duration_sec": 0.0, "sub_lang": None, "sub_origin": "local"})
            wav = extract_audio(args.source, work)
            mp4 = None if args.no_video else os.path.abspath(args.source)
            side = next((args.source + e for e in (".json3", ".vtt", ".srt")
                         if os.path.exists(args.source + e)), None)
            if not side:
                sys.exit("error: local input needs a sidecar transcript: file.json3 / .vtt / .srt")
            parse = parse_json3 if side.endswith(".json3") else parse_vtt
            lines = parse(side)

        if manifest["duration_sec"] <= 0:
            probe_out = run([need("ffprobe"), "-v", "error", "-show_entries", "format=duration",
                             "-of", "csv=p=0", wav], quiet=True)
            try:
                manifest["duration_sec"] = float(probe_out.stdout.strip())
            except ValueError:
                pass

        n_lines, n_words, flags = normalise(lines)
        doc = {
            "meta": {"source": args.source, "lang": manifest.get("sub_lang"),
                     "origin": manifest.get("sub_origin"),
                     "duration_sec": round(manifest["duration_sec"], 2)},
            "lines": n_lines, "words": n_words, "flags": flags,
        }

        place(wav, os.path.join(out, "source.wav"))
        if mp4:
            dest = os.path.join(out, os.path.basename(mp4))
            if os.path.abspath(mp4) != os.path.abspath(dest):
                shutil.copy2(mp4, dest)
        json.dump(doc, open(os.path.join(out, "words.json"), "w", encoding="utf-8"),
                  ensure_ascii=False, indent=1)
        manifest.update(stats(doc))
        json.dump(manifest, open(os.path.join(out, "manifest.json"), "w", encoding="utf-8"),
                  ensure_ascii=False, indent=2)

    s = stats(doc)
    log(f"\nok -> {out}")
    log(f"  lines={s['lines']} words={s['words']} wpm={s['wpm']} "
        f"coverage={s['coverage_pct']}% review_lines={s['review_lines']}")
    if s["flag_kinds"]:
        log("  flags: " + ", ".join(f"{k}={v}" for k, v in sorted(s["flag_kinds"].items())))


if __name__ == "__main__":
    main()
