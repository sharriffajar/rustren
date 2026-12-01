#!/usr/bin/env python3
"""tap_lrc.py — build a word-synced .lrc by tapping along to a track.

Why: free-licensed songs publish lyrics but almost never publish word timings, and
Termux has no reliable forced-aligner. Tapping is 5 minutes for a 4 minute song and is
the only honest way to get per-word stamps without ASR.

Usage:
  # put one lyric line per row in lyrics.txt, then:
  python3 tap_lrc.py lyrics.txt song.mp3 --out song.lrc --mode word
  # no audio player in Termux? play the song elsewhere and sync to the countdown:
  python3 tap_lrc.py lyrics.txt --manual --out song.lrc

Keys (no Enter needed):
  SPACE  stamp current word/line, advance
  u / BS undo the last stamp
  + / -  shift every stamp by +-50 ms (fix tapping lag)
  q      finish early (remaining items are interpolated, not real timing)

Offline/automated:
  python3 tap_lrc.py lyrics.txt --times 1.0,1.4,1.9,2.3 --out song.lrc
"""

from __future__ import annotations

import argparse
import os
import re
import subprocess
import sys
import time


def fmt(t: float) -> str:
    cs = int(round(max(0.0, t) * 100))
    m, cs = divmod(cs, 6000)
    s, cs = divmod(cs, 100)
    return f"{m:02d}:{s:02d}.{cs:02d}"


def parse_lyrics(path: str) -> list[str]:
    with open(path, encoding="utf-8-sig") as fh:
        raw = fh.read()
    lines = []
    for row in raw.replace("\r", "").split("\n"):
        row = row.strip()
        if not row or row.startswith("#"):
            continue
        lines.append(re.sub(r"\s+", " ", row))
    return lines


class TapSession:
    """Pure tapping state: no IO, no clock. Times are seconds from track start."""

    def __init__(self, lines: list[str], mode: str = "word", offset: float = 0.0) -> None:
        self.lines = lines
        self.mode = mode
        self.offset = offset
        self.items: list[tuple[int, int | None]] = []
        for li, text in enumerate(lines):
            if mode == "line":
                self.items.append((li, None))
            else:
                for wi, _w in enumerate(text.split()):
                    self.items.append((li, wi))
        self.stamps: dict[int, float] = {}
        self.cursor = 0

    # -- mutation -------------------------------------------------------- #
    def press(self, t: float) -> bool:
        if self.cursor >= len(self.items):
            return False
        self.stamps[self.cursor] = round(max(0.0, t + self.offset), 3)
        self.cursor += 1
        return True

    def undo(self) -> bool:
        if self.cursor == 0:
            return False
        self.cursor -= 1
        self.stamps.pop(self.cursor, None)
        return True

    def shift(self, delta: float) -> None:
        for k in self.stamps:
            self.stamps[k] = round(max(0.0, self.stamps[k] + delta), 3)

    @property
    def done(self) -> bool:
        return self.cursor >= len(self.items)

    def progress(self) -> tuple[int, int]:
        return self.cursor, len(self.items)

    # -- output ---------------------------------------------------------- #
    def line_starts(self) -> list[float]:
        out = []
        for li in range(len(self.lines)):
            idx = [k for k, (l, _w) in enumerate(self.items) if l == li]
            got = [self.stamps[k] for k in idx if k in self.stamps]
            out.append(got[0] if got else -1.0)
        return out

    def to_lrc(self) -> str:
        starts = self.line_starts()
        # forward-fill unknown line starts so the file stays monotonic and never
        # starts a line before the previous line's last stamped word
        last_end = 0.0
        for i, s in enumerate(starts):
            idx_line = [k for k, (l, _w) in enumerate(self.items) if l == i]
            got = [self.stamps[k] for k in idx_line if k in self.stamps]
            if s < 0:
                starts[i] = round(last_end + 0.35, 3)
            else:
                starts[i] = max(s, round(last_end + 0.05, 3))
            if self.mode == "line":
                last_end = starts[i]
            elif got:
                last_end = max(max(got), starts[i])
            else:
                # no tap for this line: reserve room for the interpolated words
                last_end = starts[i] + 0.35 * max(1, len(self.lines[i].split()))

        out = []
        for li, text in enumerate(self.lines):
            words = text.split()
            idx = [k for k, (l, _w) in enumerate(self.items) if l == li]
            if self.mode == "line":
                out.append(f"[{fmt(starts[li])}]{text}")
                continue
            stamps: list[float | None] = [self.stamps.get(k) for k in idx]
            stamps = stamps[:len(words)] + [None] * max(0, len(words) - len(stamps))
            # fill gaps by interpolating between the nearest known stamps on both sides
            known = [(i, s) for i, s in enumerate(stamps) if s is not None]
            for i, s in enumerate(stamps):
                if s is not None:
                    continue
                prev = max([(j, t) for j, t in known if j < i], default=None)
                nxt = min([(j, t) for j, t in known if j > i], default=None)
                p_i, p_t = prev if prev is not None else (-1, starts[li])
                n_i, n_t = nxt if nxt is not None else (len(stamps), starts[li] + 0.35 * len(words))
                span = max(1, n_i - p_i)
                step = (n_t - p_t) / span
                if step <= 0:
                    step = 0.12
                stamps[i] = round(max(p_t, p_t + step * (i - p_i)), 3)
            body = " ".join(f"<{fmt(float(s))}>{w}" for s, w in zip(stamps, words))
            out.append(f"[{fmt(starts[li])}]{body}")
        return "\n".join(out) + "\n"


# --------------------------------------------------------------------------- #
# playback
# --------------------------------------------------------------------------- #

def find_player() -> list[str] | None:
    from shutil import which
    for cand in (["ffplay", "-nodisp", "-autoexit", "-loglevel", "quiet"],
                 ["mpv", "--no-video", "--really-quiet"],
                 ["termux-media-player", "play"]):
        if which(cand[0]):
            return cand
    return None


def countdown(sec: float, label: str) -> None:
    for i in range(int(sec), 0, -1):
        sys.stdout.write(f"\r{label} in {i}...  (SPACE = stamp)   ")
        sys.stdout.flush()
        time.sleep(1)
    sys.stdout.write(f"\r{label} — GO                        \n")
    sys.stdout.flush()


def read_key() -> str:
    import select
    import termios
    import tty
    fd = sys.stdin.fileno()
    old = termios.tcgetattr(fd)
    try:
        tty.setcbreak(fd)
        r, _w, _x = select.select([sys.stdin], [], [], 0.05)
        if not r:
            return ""
        return sys.stdin.read(1)
    finally:
        termios.tcsetattr(fd, termios.TCSADRAIN, old)


def live(session: TapSession, audio: str | None, *, manual: bool, lead_in: float,
         player_cmd: list[str] | None) -> None:
    print(f"items to stamp: {len(session.items)}  ({'line' if session.mode == 'line' else 'word'} mode)")
    print("SPACE = stamp · u/backspace = undo · + / - = nudge 50ms · q = finish")

    proc = None
    if not manual:
        cmd = (player_cmd or find_player() or []) + ([audio] if audio else [])
        if not cmd:
            print("! no audio player found — falling back to --manual "
                  "(play the song in another app, press SPACE on 'GO')")
            manual = True
        else:
            countdown(lead_in, "playback")
            proc = subprocess.Popen(cmd, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    if manual:
        countdown(lead_in, "manual")

    start = time.monotonic()

    def now() -> float:
        return time.monotonic() - start

    try:
        while not session.done:
            key = read_key()
            if not key:
                continue
            if key == " ":
                session.press(now())
                cur, total = session.progress()
                li, wi = session.items[max(0, cur - 1)]
                preview = session.lines[li].split()[wi] if wi is not None else session.lines[li]
                print(f"  [{cur:3}/{total}] {fmt(now())}  {preview}")
            elif key in ("u", "\x7f"):
                if session.undo():
                    print(f"  undo -> {session.progress()[0]}")
            elif key == "+":
                session.shift(0.05); print("  +50ms")
            elif key == "-":
                session.shift(-0.05); print("  -50ms")
            elif key == "q":
                print("  finished early")
                break
    except KeyboardInterrupt:
        print("\n  interrupted — keeping the stamps captured so far")
    finally:
        if proc:
            proc.terminate()
            try:
                proc.wait(timeout=3)
            except subprocess.TimeoutExpired:
                proc.kill()


def main() -> None:
    ap = argparse.ArgumentParser(description="Tap along to a track to produce an enhanced .lrc")
    ap.add_argument("lyrics", help="one lyric line per row (blank lines and # comments ignored)")
    ap.add_argument("audio", nargs="?", help="audio file to play (needs a player on PATH)")
    ap.add_argument("--out", default="tapped.lrc")
    ap.add_argument("--mode", choices=("word", "line"), default="word")
    ap.add_argument("--offset", type=float, default=0.0,
                    help="seconds added to every stamp (negative = earlier)")
    ap.add_argument("--lead-in", type=float, default=3.0)
    ap.add_argument("--manual", action="store_true", help="no playback; sync to the countdown")
    ap.add_argument("--player", help="player command, e.g. 'mpv --no-video'")
    ap.add_argument("--times", help="offline: comma-separated stamp times, no playback")
    args = ap.parse_args()

    lines = parse_lyrics(args.lyrics)
    if not lines:
        sys.exit("error: no lyric lines found")
    session = TapSession(lines, mode=args.mode, offset=args.offset)

    if args.times:
        try:
            times = [float(x) for x in args.times.split(",") if x.strip()]
        except ValueError:
            sys.exit("error: --times expects comma-separated seconds, e.g. 1.0,1.4,1.9")
        if any(b <= a for a, b in zip(times, times[1:])):
            sys.exit("error: --times must be strictly increasing (each stamp later than the last)")
        for t in times:
            session.press(t)
    else:
        if not sys.stdin.isatty():
            sys.exit("error: interactive tapping needs a TTY (or pass --times)")
        player = args.player.split() if args.player else None
        live(session, args.audio, manual=args.manual or not args.audio,
             lead_in=args.lead_in, player_cmd=player)

    text = session.to_lrc()
    with open(args.out, "w", encoding="utf-8") as fh:
        fh.write(text)
    stamped, total = session.progress()
    print(f"stamped {stamped}/{total} -> {args.out}")
    if stamped < total:
        print("note: unstamped items were interpolated between their nearest stamped "
              "neighbours (uniform, not real word timing)")


if __name__ == "__main__":
    main()
